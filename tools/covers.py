#!/usr/bin/env python3
"""给已下载的 MOD 补封面（`<库>/<id>/addonimage.jpg`）。

背景：批量下载时手里只有工坊 ID，没有预览图地址，`download_add` 的 `thumb`
是 null，于是 `save_cover` 一次都没被调用——1314 个 MOD 只有 324 个靠 VPK
自带 `addonimage.*` 能显示封面，剩下 990 个在列表里是空图标。

这里反过来做：拿 ID 去问 Steam 接口要 `preview_url`，把图存到 MOD 旁边，
顺手把 `meta.json` 里那条「猜」出来的 `cover` 改成真实文件名。

- 接口直连不通（实测超时），所以 API 走代理；图片本身直连就通，直连失败再退回代理。
- 断点续跑：`addonimage.*` 已存在的目录直接跳过。
- 只加文件、只改 meta.json 的 `cover` 一个字段，不动 VPK。

用法：
  python tools/covers.py --lib I:/MOD
  python tools/covers.py --lib I:/MOD --limit 20       # 试跑
  python tools/covers.py --lib I:/MOD --dry-run        # 只统计不下载
"""

import argparse
import json
import os
import sys
import threading
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor

API = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/"
IMAGE_NAMES = ("addonimage.jpg", "addonimage.jpeg", "addonimage.png", "addonimage.gif")
SETTINGS = os.path.join(os.environ.get("APPDATA", ""), "com.saferoom.app", "settings.json")

_print_lock = threading.Lock()


def log(msg):
    with _print_lock:
        print(msg, flush=True)


def proxies(proxy_host):
    if not proxy_host:
        return {}
    if "://" not in proxy_host:
        proxy_host = "http://" + proxy_host
    return {"http": proxy_host, "https": proxy_host}


def request(url, data=None, proxy_map=None, timeout=25, headers=None):
    req = urllib.request.Request(url, data=data, headers=headers or {})
    if proxy_map:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler(proxy_map))
    else:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=timeout) as resp:
        return resp.read()


def read_proxy():
    try:
        with open(SETTINGS, encoding="utf-8") as f:
            return json.load(f).get("proxy") or None
    except Exception:
        return None


def collect(lib):
    """返回 [{id, dir, meta_path, meta}]，只收 `<id>/<id>.vpk` 这种自建库布局。"""
    out = []
    for name in sorted(os.listdir(lib)):
        folder = os.path.join(lib, name)
        if not os.path.isdir(folder) or name.startswith("."):
            continue
        # 空目录（上次中断留下的壳）不补：库里也不会显示它们
        if not any(f.lower().endswith(".vpk") for f in os.listdir(folder)):
            continue
        meta_path = os.path.join(folder, "meta.json")
        meta = {}
        if os.path.isfile(meta_path):
            try:
                with open(meta_path, encoding="utf-8-sig") as f:
                    meta = json.load(f)
            except Exception as err:
                log(f"  ! meta.json 读不了 {name}: {err}")
        wid = str(meta.get("workshopId") or name).strip()
        if not wid.isdigit():
            continue
        out.append({"id": wid, "dir": folder, "meta_path": meta_path, "meta": meta})
    return out


def has_cover(folder):
    return any(os.path.isfile(os.path.join(folder, n)) for n in IMAGE_NAMES)


def fetch_details(ids, proxy_map):
    """一次问 100 个。返回 {id: {preview_url, title}}。"""
    body = urllib.parse.urlencode(
        {"itemcount": len(ids), **{f"publishedfileids[{i}]": v for i, v in enumerate(ids)}}
    ).encode()
    raw = request(
        API,
        data=body,
        proxy_map=proxy_map,
        timeout=40,
        headers={"Content-Type": "application/x-www-form-urlencoded"},
    )
    doc = json.loads(raw)
    out = {}
    for item in doc.get("response", {}).get("publishedfiledetails", []) or []:
        pid = str(item.get("publishedfileid", ""))
        if not pid:
            continue
        out[pid] = {
            "ok": int(item.get("result", 0)) == 1,
            "preview_url": (item.get("preview_url") or "").strip(),
            "title": (item.get("title") or "").strip(),
        }
    return out


def save_image(url, folder, proxy_map):
    """下载预览图并按魔数定扩展名，返回文件名；失败返回 None。"""
    try:
        bytes_ = request(url, proxy_map=None, timeout=30)
    except Exception:
        try:
            bytes_ = request(url, proxy_map=proxy_map, timeout=30)
        except Exception as err:
            log(f"  ! 图片下载失败 {url[:60]}: {err}")
            return None
    if not bytes_:
        return None
    if bytes_.startswith(b"\x89PNG"):
        name = "addonimage.png"
    elif bytes_.startswith(b"GIF8"):
        name = "addonimage.gif"
    else:
        name = "addonimage.jpg"
    with open(os.path.join(folder, name), "wb") as f:
        f.write(bytes_)
    return name


def update_meta(entry, cover_name):
    meta = entry["meta"]
    if not meta or meta.get("cover") == cover_name:
        return
    meta["cover"] = cover_name
    tmp = entry["meta_path"] + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(meta, f, ensure_ascii=False, indent=2)
    os.replace(tmp, entry["meta_path"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", default="I:/MOD")
    ap.add_argument("--limit", type=int, default=0, help="只处理前 N 个（试跑）")
    ap.add_argument("--batch", type=int, default=100, help="每次问多少个 id")
    ap.add_argument("--workers", type=int, default=6, help="并发下图片")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    lib = args.lib.replace("\\", "/").rstrip("/")
    if not os.path.isdir(lib):
        sys.exit(f"库目录不存在：{lib}")

    proxy_host = read_proxy()
    pxy = proxies(proxy_host)
    log(f"库 {lib} · API 代理 {proxy_host or '直连'}")

    entries = collect(lib)
    todo = [e for e in entries if not has_cover(e["dir"])]
    log(f"MOD 共 {len(entries)} 个，已有封面 {len(entries) - len(todo)} 个，待补 {len(todo)} 个")
    if args.limit:
        todo = todo[: args.limit]
        log(f"试跑模式：只处理前 {len(todo)} 个")
    if args.dry_run or not todo:
        return

    # 1) 批量问预览图地址（代理不通就退回直连再试一次）
    details = {}
    ids = [e["id"] for e in todo]
    for i in range(0, len(ids), args.batch):
        chunk = ids[i : i + args.batch]
        try:
            got = fetch_details(chunk, pxy)
        except Exception as err:
            log(f"! 接口失败（{i}-{i + len(chunk)}）：{err}；改直连重试")
            try:
                got = fetch_details(chunk, None)
            except Exception as err2:
                log(f"! 直连也失败：{err2}")
                continue
        details.update(got)
        log(f"  接口 {min(i + args.batch, len(ids))}/{len(ids)} 已取地址")

    plan = []
    no_url = []
    for e in todo:
        d = details.get(e["id"])
        if not d or not d["ok"] or not d["preview_url"]:
            no_url.append(e)
            continue
        plan.append((e, d["preview_url"]))

    log(f"有待下载地址 {len(plan)} 个，接口没给图 {len(no_url)} 个")
    if args.dry_run or not plan:
        return

    # 2) 并发下图片
    done = {"ok": 0, "fail": 0}
    counter = {"n": 0}

    def work(item):
        e, url = item
        name = save_image(url, e["dir"], pxy)
        counter["n"] += 1
        if name:
            update_meta(e, name)
            done["ok"] += 1
        else:
            done["fail"] += 1
        if counter["n"] % 50 == 0:
            log(f"  进度 {counter['n']}/{len(plan)} · 成功 {done['ok']} · 失败 {done['fail']}")

    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        list(pool.map(work, plan))

    log(f"完成：成功 {done['ok']} · 失败 {done['fail']} · 无预览图 {len(no_url)}")
    if no_url:
        log("无预览图（接口不给，多为已下架/私有）：" + ", ".join(e["id"] for e in no_url[:12]))


if __name__ == "__main__":
    main()
