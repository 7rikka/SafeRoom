/**
 * L4D2 常见启动参数（Steam「启动选项」那一串）。
 *
 * 这里每一条都对应游戏里实际会发生的效果。启动选项写错时游戏**不会报错**，
 * 只是「看起来没生效」，用户很难分清是参数没用还是根本没读到——所以别凭印象
 * 往里加条目，宁可少列几条。
 *
 * 单个参数的完整清单在 Valve Developer Wiki（Command Line Options），
 * 其中绝大部分是引擎通用项，不是 L4D2 专属。
 */

export type LaunchGroup = "boot" | "video" | "perf" | "net" | "misc";

export interface LaunchArg {
  /** 稳定 id，用于判断「这一条在不在当前参数里」 */
  id: string;
  /** 点一下就插进输入框的原文；可以是多个参数（分辨率要 `-w` `-h` 成对） */
  insert: string;
  /** 中文短名 */
  name: string;
  desc: string;
  group: LaunchGroup;
  /** caution = 有副作用，插进去时在按钮上标一下 */
  level?: "caution";
}

export const LAUNCH_GROUPS: { key: LaunchGroup; label: string }[] = [
  { key: "boot", label: "启动" },
  { key: "video", label: "画面" },
  { key: "perf", label: "性能" },
  { key: "net", label: "联机" },
  { key: "misc", label: "进阶" },
];

export const LAUNCH_ARGS: LaunchArg[] = [
  {
    id: "novid",
    insert: "-novid",
    name: "跳过片头",
    desc: "直接进主菜单，省掉每次启动那几秒 Valve 片头。",
    group: "boot",
  },
  {
    id: "console",
    insert: "-console",
    name: "开控制台",
    desc: "启动即打开控制台，进游戏不用再按 ~；配合 -condebug 才会把输出写进文件。",
    group: "boot",
  },
  {
    id: "condebug",
    insert: "-condebug",
    name: "控制台写日志",
    desc: "输出落到 left4dead2/console.log。崩溃、掉线、MOD 报错时翻它比看屏幕强。",
    group: "boot",
  },
  {
    id: "dev",
    insert: "-dev",
    name: "开发者模式",
    desc: "控制台多出诊断信息，部分调试命令需要它才可用；正常游玩不必开。",
    group: "boot",
  },
  {
    id: "windowed",
    insert: "-windowed -noborder",
    name: "无边框窗口",
    desc: "窗口化但去掉标题栏，看起来像全屏、切出去又快。-noborder 必须和 -windowed 一起才有效。",
    group: "video",
  },
  {
    id: "resolution",
    insert: "-w 1920 -h 1080",
    name: "分辨率",
    desc: "窗口模式下指定渲染分辨率，数字直接改（2K 就写 -w 2560 -h 1440）。全屏时游戏按显示器来，不用写。",
    group: "video",
  },
  {
    id: "fullscreen",
    insert: "-fullscreen",
    name: "强制全屏",
    desc: "游戏里改成窗口模式后想强制回全屏时用；和 -windowed 同时写会互相打架。",
    group: "video",
  },
  {
    id: "novsync",
    insert: "-novsync",
    name: "关垂直同步",
    desc: "降低输入延迟，代价是可能出现画面撕裂；开了显卡的 G-Sync/FreeSync 就别关。",
    group: "video",
  },
  {
    id: "fpsmax",
    insert: "+fps_max 0",
    name: "解除帧率上限",
    desc: "默认最高 300。写 0 表示不限制（部分版本仍按 300 算）；想省电防过热就改成 120。",
    group: "video",
  },
  {
    id: "queue",
    insert: "+mat_queue_mode 2",
    name: "多核渲染",
    desc: "双核以上建议开，帧数更稳；个别老机器上会贴图闪烁，遇到就删掉这条。",
    group: "perf",
  },
  {
    id: "high",
    insert: "-high",
    name: "高优先级",
    desc: "让游戏进程优先拿 CPU。后台还开着录屏、浏览器时能少卡几下，但会拖慢别的程序。",
    group: "perf",
  },
  {
    id: "tickrate",
    insert: "-tickrate 100",
    name: "本地服 100tick",
    desc: "自己开本地服务器时的 tickrate；进别人的服务器不起作用。",
    group: "net",
  },
  {
    id: "rate",
    insert: "+rate 100000",
    name: "放宽速率上限",
    desc: "高延迟、丢包时把客户端带宽上限调高；服务器本身限速的话改了也没用。",
    group: "net",
  },
  {
    id: "language",
    insert: "-language schinese",
    name: "简体中文",
    desc: "强制界面语言，和 Steam 客户端语言不一致时用；可换成 english / tchinese。",
    group: "misc",
  },
  {
    id: "exec",
    insert: "+exec autoexec.cfg",
    name: "执行配置文件",
    desc: "一次套用一堆设置。把 autoexec.cfg 放到 left4dead2/cfg/ 下，参数里用引号包住带空格的文件名。",
    group: "misc",
  },
  {
    id: "insecure",
    insert: "-insecure",
    name: "关闭 VAC",
    desc: "只用于连未开 VAC 的服务器；日常联机会被 VAC 服直接踢出，也不要在装了 MOD 的公开服里开。",
    group: "misc",
    level: "caution",
  },
  {
    id: "nosound",
    insert: "-nosound",
    name: "静音启动",
    desc: "挂机、多开时用；开了之后游戏内的音量设置基本不起作用。",
    group: "misc",
    level: "caution",
  },
];

/** 参数作为「一个词」出现时不需要引号；带空格就得包起来，否则会被切成两个 */
function quoteToken(token: string): string {
  return /\s/.test(token) ? `"${token}"` : token;
}

/**
 * 把参数串切成一个个参数。
 *
 * 规则和后端 `commands.rs::split_launch_args` 一致（空白分隔、单双引号成组），
 * 两边不一致就会出现「预览里 5 个参数、游戏只吃到 3 个」这种最难查的问题。
 */
export function splitArgs(raw: string): string[] {
  const out: string[] = [];
  let current = "";
  let quote: string | null = null;
  for (const ch of raw) {
    if (quote) {
      if (ch === quote) quote = null;
      else current += ch;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (/\s/.test(ch)) {
      if (current) {
        out.push(current);
        current = "";
      }
    } else {
      current += ch;
    }
  }
  if (current) out.push(current);
  return out;
}

/** 把参数数组拼回一行，带空格的重新加引号（复制给 Steam 时用这个，别用原始输入） */
export function joinArgs(tokens: string[]): string {
  return tokens.map(quoteToken).join(" ");
}

function isFlag(token: string): boolean {
  return (token.startsWith("-") || token.startsWith("+")) && token.length > 1;
}

/** 条目插入的那几个 token（`-w 1920 -h 1080` 是 4 个） */
function tokensOf(entry: LaunchArg): string[] {
  return splitArgs(entry.insert);
}

/** 这条参数是不是已经在当前串里（值也必须都在，避免只留了 `-w` 丢了 `1920`） */
export function hasArg(tokens: string[], entry: LaunchArg): boolean {
  return tokensOf(entry).every((token) => tokens.includes(token));
}

/** 点一下常用参数：没有就整组追加，有就整组去掉 */
export function toggleArg(raw: string, entry: LaunchArg): string {
  const want = tokensOf(entry);
  const tokens = splitArgs(raw);
  if (want.every((token) => tokens.includes(token))) {
    for (const token of want) {
      const at = tokens.indexOf(token);
      if (at >= 0) tokens.splice(at, 1);
    }
    return joinArgs(tokens);
  }
  const missing = want.filter((token) => !tokens.includes(token));
  return joinArgs([...tokens, ...missing]);
}

export interface ArgRow {
  /** `-novid` / `+fps_max`；孤立的值这一栏为空 */
  flag: string;
  /** 跟在参数后面的值，例如 `-w 1920` 的 1920 */
  values: string[];
  /** 收录过就有中文名，没有则为 null */
  name: string | null;
  desc: string;
  known: boolean;
  /** 成对参数的后半截（`-noborder`、`-h`）：说明只写「和谁一起用」，别重复一整段 */
  secondary: boolean;
}

/** 值可能决定归属（`-w 1920` 与 `-w 2560` 是同一条参数），所以先切词、再逐行认 */
function resolveRow(flag: string, values: string[]): ArgRow {
  const lower = (text: string) => text.toLowerCase();
  const base = { flag, values, secondary: false };
  if (!flag) {
    return {
      ...base,
      name: null,
      known: false,
      desc: "单独的值，前面没有对应的参数：多半是漏写了一个 - 或 +。",
    };
  }

  const wanted = [flag, ...values].map(lower);
  let lead: LaunchArg | null = null;
  for (const arg of LAUNCH_ARGS) {
    const tokens = tokensOf(arg).map(lower);
    if (tokens[0] !== wanted[0]) continue;
    lead ??= arg;
    // 整组完全对上才算精确命中：`-w 2560` 不该被认成预置的 1920×1080
    if (tokens.length === wanted.length && tokens.every((t, i) => t === wanted[i])) {
      return { ...base, name: arg.name, desc: arg.desc, known: true };
    }
  }
  if (lead) {
    return {
      ...base,
      name: lead.name,
      desc: lead.desc,
      known: true,
    };
  }

  // 成对参数的后半截：`-noborder` 本身不是某条参数的开头，但它属于 -windowed 那一组
  const partner = LAUNCH_ARGS.find((arg) => tokensOf(arg).map(lower).includes(wanted[0]));
  if (partner) {
    return {
      ...base,
      name: partner.name,
      desc: `和 ${tokensOf(partner)[0]} 一起用：${partner.desc}`,
      known: true,
      secondary: true,
    };
  }

  // 认不出来的单独标出来，而不是干脆不显示：写错一个字母时，
  // 界面上唯一的线索就是这里——Steam 那边只会默默不生效。
  return {
    ...base,
    name: null,
    known: false,
    desc: "未收录的参数：会原样传给游戏，拼错时不会有任何提示。",
  };
}

/** 生成预览用的逐条说明（参数 + 它后面的值 + 中文解释） */
export function previewArgs(tokens: string[]): ArgRow[] {
  const rows: ArgRow[] = [];
  for (const token of tokens) {
    if (isFlag(token)) {
      rows.push(resolveRow(token, []));
      continue;
    }
    const last = rows[rows.length - 1];
    if (last && last.flag) {
      // 值补进来之后归属可能变（`-w` 后面那个数字），重新认一次
      rows[rows.length - 1] = resolveRow(last.flag, [...last.values, token]);
    } else {
      rows.push(resolveRow("", [token]));
    }
  }
  return rows;
}
