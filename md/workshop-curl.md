# 工坊解析 curl 速查

想在应用外面单独验证「工坊解析」这条链路时用这份。每条命令都在本机 Git Bash 里跑过，
`ID` / `PROXY` 换成自己的即可。字段含义和完整调用链见 [`workshop-api.md`](./workshop-api.md)，
这里只给**能直接粘的命令**和实测结果。

先说结论（2026-11-13 22:50 左右实测，Clash 在 `127.0.0.1:7897`）：

| 目标 | 直连 | 走代理 |
| --- | --- | --- |
| `api.steampowered.com`（详情 / 合集） | ✅ 200（0.7～1.6s） | 也能通，通常更快，但多绕一跳 |
| `cdn.steamusercontent.com`（直链下载） | ✅ 206 / Range 可用 | ❌ 反而慢 |
| `steamcommunity.com`（网页 / 作者 XML） | ❌ 超时（`000`，10s 都没响） | ✅ 200 |

> 这条链路**本身就不稳**：同一分钟内既有 200 也有 20s 超时（应用里为此加了「重试一次」和
> 600ms 退避）。curl 报 `(28)` 或 `(35) schannel … handshake` 先重试两次再怀疑命令写错；
> API 若直连一直不通，给它也加上 `-x "$PROXY"` 即可（实测走代理 0.6s）。

```bash
# 后面所有命令都用到这两个变量
ID=1086464333
PROXY=http://127.0.0.1:7897
UA="SafeRoom/0.0.1"        # 应用里的 USER_AGENT = "SafeRoom/" + Cargo.toml 版本
```

> 不带 UA 也能通，但带上和应用一致，出问题时两边日志能对上。Steam 不校验它。

> 下文所有中间文件都写在**当前目录**（`item.json` / `batch.json` / `page.html` …）。
> 别写 `/tmp`：Git Bash 里那条路径 Windows 版 `python` 不认，`open()` 会直接
> `FileNotFoundError`。先 `cd` 到自己建的临时目录再跑。

## 一、解析 id（不联网）

应用认这几种输入（`workshop::parse_id`）：`?id=123`、`&id=123`、
`steam://url/CommunityFilePage/123`、纯数字、分享链接末尾的纯数字。

```bash
LINK="https://steamcommunity.com/sharedfiles/filedetails/?id=1086464333&searchtext=x"
echo "$LINK" | grep -o 'id=[0-9]*' | head -1 | cut -d= -f2      # → 1086464333
echo "$LINK" | grep -o '[0-9]\{5,\}' | tail -1                   # 兜底：最长那段数字
```

## 二、物品详情（主力接口，无需 key）

```bash
curl -sS --max-time 20 \
  -X POST "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/" \
  -H "User-Agent: $UA" \
  -H "Content-Type: application/x-www-form-urlencoded" \
  --data "itemcount=1&publishedfileids[0]=$ID&language=7" \
  -o "item.json" -w "%{http_code} %{time_total}s\n"
```

实测：`200 0.76s`，返回约 3 KB。关键字段：

```bash
python - <<'PY'
import json
d = json.load(open('item.json', encoding='utf-8'))
i = d['response']['publishedfiledetails'][0]
print('result     ', i['result'])            # 1=正常；9=不是合集；8/其他=删除/私有
print('title      ', i['title'])
print('creator    ', i['creator'])           # steamID64
print('file_size  ', i['file_size'])         # ⚠ 字符串，不是数字
print('time       ', i['time_created'])      # ⚠ Unix 秒，界面要 ×1000
print('tags       ', [t['tag'] for t in i.get('tags', [])])
print('preview_url', i.get('preview_url'))
print('file_url   ', i.get('file_url'))      # ⚠ 有时效，解析完尽快下
PY
```

实测输出：

```
result      1
title       [AOT/SNK] Armored Titan as Charger
creator     76561198099877724
file_size   31668828
time        1500755392
tags        ['Charger', 'Special Infected']
preview_url https://images.steamusercontent.com/ugc/832455393925221871/46D0824D…/
file_url    https://cdn.steamusercontent.com/ugc/832455393925220317/4A5066AA…/
```

三个必踩的坑：

- `file_size` 是**字符串**（`"31668828"`），按数字取会拿到 0。
- `time_created` / `time_updated` 是**秒**，不是毫秒。
- `language=7` 基本无效：正文简介是作者手写的，Steam 不做机翻，要中文只能抓网页（第五节）。

## 三、批量查（一次最多 100 条）

`itemcount` 必须和 `publishedfileids[i]` 的个数一致；下标从 0 开始、连续。

```bash
ids=(1086464333 3727233094 2734779756)
form="itemcount=${#ids[@]}"
for i in "${!ids[@]}"; do form="$form&publishedfileids[$i]=${ids[$i]}"; done

curl -sS --max-time 20 \
  -X POST "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/" \
  -H "User-Agent: $UA" --data "$form" -o batch.json -w "%{http_code}\n"

python -c "
import json;r=json.load(open('batch.json',encoding='utf-8'))['response']
print('result',r['result'],'count',r['resultcount'])
for it in r['publishedfiledetails']: print(it['publishedfileid'],it['result'],it.get('title','')[:40])
"
```

实测：

```
result 1 count 3
1086464333 1 [AOT/SNK] Armored Titan as Charger
3727233094 1 GIB VARIANTS & Special infected custom g
2734779756 1 Halo: Gravemind Lazerging setup
```

返回顺序**不保证**和请求顺序一致，按 `publishedfileid` 自己配对（应用里就是这么做的）。

## 四、合集：探测 + 展开

合集在物品接口里也返回 `result=1`，`file_url` 指向的是**封面 jpg**，所以必须先问合集接口。

```bash
# 1) 探测是不是合集
curl -sS --max-time 20 \
  -X POST "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/" \
  -H "User-Agent: $UA" \
  --data "collectioncount=1&publishedfileids[0]=$ID"
```

普通物品的返回（`result=9` = 不是合集）：

```json
{"response":{"result":1,"resultcount":0,
 "collectiondetails":[{"publishedfileid":"1086464333","result":9}]}}
```

真合集（`result=1` + `children`，**只有 id 和顺序**，标题/大小还得回第二节批量查）：

```bash
curl -sS --max-time 20 \
  -X POST "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/" \
  -H "User-Agent: $UA" \
  --data "collectioncount=1&publishedfileids[0]=2734779756" \
| python -c "
import sys,json;c=json.load(sys.stdin)['response']['collectiondetails'][0]
print(c['publishedfileid'], c['result'], len(c['children']))
print(c['children'][:2])
"
```

实测（Halo 那个合集）：

```
2734779756 1 238
[{'publishedfileid': '239131230', 'sortorder': 0, 'filetype': 0}, {'publishedfileid': '846676312', 'sortorder': 1, 'filetype': 0}]
```

然后把这 238 个 id 按第三节**每 100 个一批**灌进物品接口。合集也支持直接查：

```bash
curl -sS -X POST "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/" \
  -H "User-Agent: $UA" --data "collectioncount=1&publishedfileids[0]=$ID&language=7"
```

## 五、工坊网页 HTML（中文标题 / 评分 / 标签分组 / 截图 / 作者）

**必须走代理**：`steamcommunity.com` 在国内基本超时（实测直连 `000`，10s 无响应）。

```bash
curl -sS --max-time 25 -x "$PROXY" \
  -H "User-Agent: $UA" \
  -H "Accept-Language: zh-CN,zh;q=0.9" \
  "https://steamcommunity.com/sharedfiles/filedetails/?id=$ID&l=schinese" \
  -o page.html -w "%{http_code} %{size_download}B %{time_total}s\n"
```

实测：`200 96099B 3.4s`（同一个 id 直连是超时）。

```bash
python - <<'PY'
import re, glob
h = open('page.html', encoding='utf-8', errors='replace').read()

def pick(pat, n=1):
    m = re.search(pat, h, re.S)
    return m.group(n).strip() if m else None

print('标题  ', pick(r'class="workshopItemTitle">(.*?)</div>'))
print('评价数', pick(r'class="numRatings"[^>]*>(.*?)<'))
print('星级  ', pick(r'class="fileRating"[^>]*>(.*?)</div>'))
print('作者  ', pick(r'class="friendBlockContent">\s*(.*?)\s*<br>'))
PY
```

实测：

```
标题   [AOT/SNK] Armored Titan as Charger
评价数 444 个评价
```

`?l=schinese` 只是告诉 Steam「给我中文版页面」：作者填过多语言标题时才拿得到中文，
纯英文条目抓回来还是英文（上面这个就是）。

网页里还有接口完全不给的东西，需要就自己抓：`标签分组`（Game Content / Game Modes）、
`screenshot`（截图 URL）、`父合集`（这个物品被收进哪些合集）。解析规则见
`workshop.rs` 的 `parse_tag_groups` / `parse_screenshots` / `parse_parent_collections`。

## 六、作者昵称（兜底，别当主路径）

主路径是从第五节那页 HTML 里抠（`parse_creator_name`）。这个 XML 接口**限流极凶**，
同一出口连着查就 429（应用里 1.5s / 3s 退避重试两次）。

```bash
STEAMID=76561198099877724     # 就是详情里的 creator
curl -sS --max-time 25 -x "$PROXY" -H "User-Agent: $UA" \
  "https://steamcommunity.com/profiles/$STEAMID/?xml=1" -o author.xml \
  -w "%{http_code} %{size_download}B\n"

python -c "
import re;t=open('author.xml',encoding='utf-8').read()
m=re.search(r'<steamID><!\[CDATA\[(.*?)\]\]></steamID>',t);print(m.group(1) if m else t[:200])
"
```

实测：`200 5465B` → `Mixnace`（不挂代理是 `000`）。

## 七、CDN 直链：先看头，再按 Range 取

`file_url` 来自第二节的返回，**匿名可下、无需 Cookie**，直连最快（别套代理）。

```bash
URL="https://cdn.steamusercontent.com/ugc/832455393925220317/4A5066AA…/"   # 用自己解析到的
curl -sS --max-time 15 -I -H "User-Agent: $UA" -H "Range: bytes=0-0" "$URL" | head -12
```

实测头（走代理时前面会多一行 `HTTP/1.1 200 Connection Established`，那是代理在应答）：

```
HTTP/1.1 200 OK
Content-Length: 31668828
Content-Type: application/octet-stream
Accept-Ranges: bytes           ← 支持分段，应用靠这个开 4~8 线程
ETag: "0x8D4D14066AB09E8"
```

```bash
# 只取前 1KB 验魔数（VPK 是 34 12 AA 55）
curl -sS --max-time 20 -r 0-1023 -H "User-Agent: $UA" "$URL" -o head.bin -w "%{http_code}\n"
xxd head.bin | head -1
```

实测：`206`，`3412 aa55 0100 0000 …` → VPK v1，没跑偏。

## 八、一条命令走完全流程

```bash
#!/usr/bin/env bash
# 用法：bash ws.sh "https://steamcommunity.com/sharedfiles/filedetails/?id=1086464333" [代理]
set -euo pipefail
UA="SafeRoom/0.0.1"; PROXY="${2:-http://127.0.0.1:7897}"
ID=$(printf '%s' "$1" | grep -o 'id=[0-9]*' | head -1 | cut -d= -f2 || true)
[ -n "${ID:-}" ] || { echo "链接里没有 id"; exit 1; }

curl -sS --max-time 20 -X POST \
  "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/" \
  -H "User-Agent: $UA" --data "itemcount=1&publishedfileids[0]=$ID&language=7" \
  -o "ws-item.json"

python - "$ID" <<'PY'
import json, sys
i = json.load(open('ws-item.json', encoding='utf-8'))['response']['publishedfiledetails'][0]
print(f"id={i['publishedfileid']} result={i['result']}")
print(f"标题={i.get('title')}\n作者={i.get('creator')}\n大小={int(i.get('file_size',0))/1048576:.1f} MB")
print(f"标签={[t['tag'] for t in i.get('tags', [])]}")
print(f"直链={i.get('file_url')}")
PY

# 是不是合集：9 = 不是
curl -sS --max-time 20 -X POST \
  "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/" \
  -H "User-Agent: $UA" --data "collectioncount=1&publishedfileids[0]=$ID" \
| python -c "
import sys,json;c=json.load(sys.stdin)['response']['collectiondetails'][0]
print('合集' if c['result']==1 else '单个物品', (f\"{len(c['children'])} 个子项\" if c['result']==1 else ''))
"

# 网页（中文标题 / 评分）：抓不到不报错
curl -sS --max-time 25 -x "$PROXY" -H "User-Agent: $UA" \
  -H "Accept-Language: zh-CN,zh;q=0.9" \
  "https://steamcommunity.com/sharedfiles/filedetails/?id=$ID&l=schinese" -o ws-page.html \
  && python -c "
import re;h=open('ws-page.html',encoding='utf-8',errors='replace').read()
m=re.search(r'class=\"workshopItemTitle\">(.*?)</div>',h,re.S);print('网页标题=',m.group(1).strip() if m else '-')
" || echo "网页抓取失败（代理？）"
```

两点提醒：

- `set -euo pipefail` 下**任一 curl 失败就整体退出**。这条链路抽风是常态，想让它尽量跑完，
  把 `set -e` 去掉、或给前两条 curl 加 `|| echo "接口不通，跳过"`。
- 脚本里 API 是直连的（正常情况最快）。如果本机 `api.steampowered.com` 直连不通，
  给前两条 curl 补上 `-x "$PROXY"`。

## 九、排错对照

| 现象 | 含义 | 处理 |
| --- | --- | --- |
| `curl: (28)` / `000` + `time_total≈10s` | 连不上（被墙 / DNS 污染） | `api` 换个时间重试；`steamcommunity.com` **必须**挂代理 |
| `curl: (35) schannel … handshake` | TLS 握手被掐断（代理规则/链路上游不通） | 换出口（直连 ↔ 代理）、重试；不是命令写错 |
| `curl: (7) CONNECT tunnel failed, response 502` | 代理自己拒绝了 CONNECT | 那台代理没放行这个域名，换一个端口/节点 |
| `403` | 被中间设备或 CDN 拦 | 检查代理；CDN 直链别套代理 |
| `429` | 限流（作者 XML 最常见） | 等 1.5s / 3s 退避，别循环猛查 |
| `result` 不是 1 | 物品不存在 / 已删除 / 私有 | `9` 专指「这个 id 不是合集」 |
| 返回是 HTML 而不是 JSON | 被劫持 / 代理返回错误页 | 看 `head -c 200` 的内容，通常是代理的报错页 |
| `file_size` 为 0 | 按数字解析了字符串 | 转 `int()` |
| 时间是 1970 年 | 把秒当毫秒 | `×1000` |
| 下下来的文件不是 VPK | `file_url` 拿到的是封面 jpg（合集） | 先做第四节的合集探测 |

## 附：和代码的对应关系

| 本文小节 | 代码 |
| --- | --- |
| 一、解析 id | `workshop::parse_id` |
| 二、物品详情 | `details_json` / `detail_json` / `fetch` |
| 三、批量 | `details_json`（`DETAILS_PER_CALL = 100`） |
| 四、合集 | `collection_children` / `fetch_collection` |
| 五、网页 | `scrape_page`（含 `parse_rating` / `parse_tag_groups` / `parse_screenshots` / `parse_parent_collections`） |
| 六、作者 | `fetch_author_name` |
| 七、直链 | `download_stream` / 分块下载（`MIN_PARALLEL_SIZE`） |

超时与身份：所有请求都走 `agent()` —— `connect 6s` / 总 `15s`（网页 `12s`）/ UA `SafeRoom/<版本>`；
代理策略是「手填优先，没填就跟 Windows 系统代理」，所以 curl 里用 `-x` 手工指定就行。
