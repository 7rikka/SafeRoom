# 库内加载顺序 `order.json`

`order.json` 是**库级**文件，只记一件事：这个库里的 MOD 按什么顺序加载。
每个 MOD 自己的信息（工坊 id / 标题 / 中文标题 / 简介 / 标签 / 拆包统计 / 自定义名）
都跟着 MOD 走，存在它文件夹里的 [`meta.json`](./mod-meta-json.md)。

- 位置：`<库目录>/.saferoom/order.json`
- 代码：`src-tauri/src/mods_meta.rs`（结构 `OrderFile`，读写 `OrderStore`）
- 目录：`<库目录>/.saferoom/` 还放 `state.json`（自建库启停）、`folders.json`（虚拟分组）、
  `lists.json`（MOD 清单）、`groups.json`（多 VPK 组）、`author-cache.json`（作者昵称）、
  `path-index.json`（冲突检测的路径索引）、`scan-cache.json`（扫描缓存）。
  旧版本用的是 `.l4d2mm`，`state_dir()` 会整目录改名迁移一次，改不动就继续用旧目录名。

## 一、结构

```json
{
  "order": ["2927231410/2927231410.vpk", "141632373/141632373.vpk"]
}
```

| 键 | 类型 | 说明 |
| --- | --- | --- |
| `order` | `string[]` | 相对库根的路径（正斜杠）。越靠前越**优先**——同名文件冲突时，后加载的覆盖先加载的，所以排在前面的先被盖 |

- 键的归一化：`key()` 做「反斜杠转正斜杠 + 转小写」，手写 `WORKSHOP\1.VPK` 也能对上扫描出来的
  `workshop/1.vpk`。
- 列表可能包含库里已经没有的条目（删 MOD 时只在自己的库上删）。读取时**不清理**，只忽略——
  移动硬盘拔了、库暂时读不到时，顺序不该被当成垃圾洗掉。
- 文件坏了 / 不存在当空表处理，下次保存重建。

## 二、为什么只剩这一件事

自定义名、工坊信息、简介、拆包统计都只对**某一个** MOD 有意义，写进库级文件等于同一份信息存两遍，
谁覆盖谁全靠调用顺序；平铺在库根的 vpk 更是全库共用一份，读出来可能是别人的封面 / sha1。
把它们全部搬进各自的 `meta.json` 之后，库级只剩「先后关系」——它不是任何 MOD 的属性，只能记在库旁边。

## 三、哪些时候写

| 动作 | 入口 | 说明 |
| --- | --- | --- |
| 全库扫描 | `mods_scan` | `complete_order()` 给新来的 MOD 补位置（全库 1..N），合集成员被拆开的顺手并拢；有变化才落盘 |
| 拖拽 / 上下移 | `mods_reorder` | 重排 + 并拢合集块，返回排好的名字列表 |
| 保存加载顺序 | `mods_order_save` | 同上，另外把顺序同步进启停状态（游戏库即 `addonlist.txt`） |
| 应用清单 | `list_apply_push` | 按清单顺序重排一次，再写 `addonlist.txt` |
| 新建 / 编辑合集 | `group_create` / `group_add_members` / `group_set_members` | 只并拢成员位置；写盘失败不影响建合集 |
| 删除 MOD | `mod_delete` / `mod_delete_many` | 从顺序里摘掉（文件连同它的 `meta.json` 一起进回收站） |

并发：`SAVE_LOCK` 把「读回 → 改 → 落盘」包成一步，重排、扫描补全、删 MOD 同时跑也不会互相盖。
锁**不跨**网络 / 读 vpk 的等待，只包住那三步。

## 四、游戏库不存这个文件

`LibraryContext::order_store()` 对游戏库（`left4dead2/addons`）返回 `OrderStore::disabled()` 空壳：
不读旧文件（免得残留数据冒充当前状态）、`save()` 直接返回。

理由：游戏只认 `addonlist.txt`，那边的加载顺序由它决定；库级再存一份，两边一旦不一致就是
「界面上排好了、游戏里没变」。所以游戏库的 `priorityRank` 来自 `addonlist.txt` 的条目顺序。

## 五、从 `mods.json` 迁移

旧版本这个文件叫 `mods.json`，结构是 `{ "mods": {...}, "order": [...] }`，里面还塞了
标题 / 简介 / 标签 / 拆包结果 / 自定义名。打开库时：

1. `mods.json` 存在、`order.json` 不存在 → 直接 `rename`，**不解析、不重写**；
2. 读出 `order` 之后第一句是 `serde` 只认 `order` 字段，其余字段在下次保存时自然消失；
3. 改名失败（被杀软拦、文件只读）就继续读旧文件，顺序不会丢，日志里留一条 warn。

> 迁移是一次性的，不需要手工删 `mods.json`：只要改名成功，它就不在了。
> 实测一个 7 个 MOD 的库：`mods.json` 12.5KB → `order.json` 248B，加载顺序逐条一致。

## 六、读取方

- `mods_scan` / `mod_delete` / `mod_delete_many` → `order.apply(&mut mods)` 只填 `priorityRank`
  （0 基，界面显示 `#1` 起）。标题、工坊字段等在扫描时已从各自的 `meta.json` 读进 `ModEntry`。
- 合集成员必须连续加载：`coalesce_blocks()` 把成员收拢到第一个成员的位置，块内顺序以
  `groups.json` 为准（那才是用户调的合集内顺序）。
