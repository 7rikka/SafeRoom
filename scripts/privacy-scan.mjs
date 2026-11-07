#!/usr/bin/env node
/* privacy-scan: ignore-file —— 本文件的规则里天然写着「像隐私的字符串」，扫自己会自曝 */
/**
 * 提交前隐私扫描 —— 命中阻断级规则时以非 0 退出，pre-commit 钩子据此放弃本次提交。
 *
 *   node scripts/privacy-scan.mjs            # 扫暂存区（默认，钩子用的就是这个）
 *   node scripts/privacy-scan.mjs --all      # 扫所有被 Git 追踪的文件（全量体检）
 *   node scripts/privacy-scan.mjs --list     # 只列出会扫哪些文件，不检查
 *
 * 两级规则：
 *   block  直接放弃提交：本机用户目录、密钥、私网/公网 IP、密码赋值、敏感文件名
 *   warn   只提示不阻断：公开邮箱、真实 SteamID64（工坊作者 ID 属于公开信息）
 *
 * 例外写法：
 *   文件前 10 行内出现 `privacy-scan: ignore-file`  → 整个文件跳过（会在输出里列出来）
 *   某行行尾或上一行出现 `privacy-scan: ignore <规则id>` → 跳过该行
 */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const MAX_BYTES = 2 * 1024 * 1024; // 超过就不读，按二进制跳过
const BINARY_PROBE = 8000;

/** 占位账号名：文档 / 示例里常见，不算泄露 */
const PLACEHOLDER_HOME = new Set(
  [
    "demo",
    "user",
    "username",
    "yourname",
    "your-name",
    "name",
    "you",
    "me",
    "example",
    "sample",
    "test",
    "tester",
    "foo",
    "bar",
    "xxx",
    "someuser",
    "someone",
    "runner",
    "public",
    "default",
    "default user",
  ].map((s) => s.toLowerCase()),
);

const EMAIL_EXT = /\.(png|jpe?g|gif|svg|webp|ico|bmp|vpk|vtf|vmt|vmdl|md|json|ts|js|mjs|cjs|rs|vue|css|html?|toml|lock|txt)$/i;
const EMAIL_DOMAIN_OK = /^(?:example\.(?:com|org|net)|localhost|.*\.local)$/i;

/** @type {{id:string,label:string,severity:'block'|'warn',re:RegExp,allow?:(m:RegExpMatchArray)=>boolean,hint?:string,sensitive?:boolean}[]} */
const RULES = [
  {
    id: "win-home-path",
    label: "Windows 本机用户目录绝对路径",
    severity: "block",
    re: /[A-Za-z]:[\\/]{1,4}Users[\\/]{1,4}([A-Za-z0-9._-]+)/g,
    allow: (m) => PLACEHOLDER_HOME.has(m[1].toLowerCase()),
    hint: "改成 %USERPROFILE% / %LOCALAPPDATA% 或相对路径",
  },
  {
    id: "unix-home-path",
    label: "Unix 本机用户目录绝对路径",
    severity: "block",
    re: /\/(?:Users|home)\/([A-Za-z0-9._-]+)(?:\/|\b)/g,
    allow: (m) => PLACEHOLDER_HOME.has(m[1].toLowerCase()),
    hint: "改成 $HOME / ~ 或相对路径",
  },
  {
    id: "private-key",
    label: "私钥文件内容",
    severity: "block",
    re: /-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----/g,
    hint: "密钥不要进仓库，用环境变量或本地 config",
  },
  {
    id: "cloud-credential",
    label: "云服务 / 平台密钥",
    severity: "block",
    re: /\b(?:AKIA[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{30,}|xox[abprs]-[A-Za-z0-9-]{10,}|sk-(?:ant-)?[A-Za-z0-9_-]{20,}|AIza[0-9A-Za-z_-]{35})\b/g,
    sensitive: true,
    hint: "删掉并立刻在平台侧吊销",
  },
  {
    id: "jwt",
    label: "JWT 令牌",
    severity: "block",
    re: /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g,
    sensitive: true,
    hint: "令牌属于凭据，改成运行时读取",
  },
  {
    id: "bearer-token",
    label: "Bearer 令牌",
    severity: "block",
    re: /\bBearer\s+[A-Za-z0-9._~+/-]{20,}/g,
    sensitive: true,
  },
  {
    id: "secret-assignment",
    label: "疑似硬编码密码 / 密钥赋值",
    severity: "block",
    re: /\b(?:api[_-]?key|apikey|secret|client[_-]?secret|access[_-]?token|refresh[_-]?token|auth[_-]?token|password|passwd|pwd)\b\s*[:=]\s*(["'`])([^"'`\n]{8,})\1/gi,
    allow: (m) => {
      const v = m[2].trim().toLowerCase();
      if (!v) return true;
      if (["null", "none", "undefined", "false", "true", "string"].includes(v)) return true;
      // 占位符：<your-key> / $ENV / ${ENV} / 前后带尖括号 / 全是 x 或 *
      if (/^[<$%{].*[>}$%]$/.test(v)) return true;
      if (/^[x*·•]{4,}$/.test(v)) return true;
      if (/^(?:your|my|example|sample|test|dummy|placeholder|changeme|todo)/.test(v)) return true;
      if (v.includes("${") || v.includes("process.env") || v.includes("os.environ")) return true;
      return false;
    },
    sensitive: true,
    hint: "改成运行时配置（设置页 / 环境变量），不要写进源码",
  },
  {
    id: "private-ip",
    label: "私网 IP（暴露内网结构）",
    severity: "block",
    re: /\b(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b/g,
    hint: "换成 127.0.0.1 示例或占位地址",
  },
  {
    id: "public-ip",
    label: "公网 IP",
    severity: "warn",
    re: /\b(?!(?:127|10|0|255|192)\.)(?!(?:172\.(?:1[6-9]|2\d|3[01]))\.)\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b/g,
    allow: (m) => {
      const ip = m[0];
      // 文档 / 保留 / 测试网段（RFC5737 等），本来就只用于举例
      if (/^(?:192\.0\.2|198\.51\.100|203\.0\.113|198\.1[89]|233\.252\.0)\./.test(ip)) return true;
      // 显而易见的假 IP 与公共 DNS
      if (/^(?:1\.2\.3\.4|2\.2\.3\.4|5\.6\.7\.8|1\.1\.1\.1|8\.8\.8\.8|8\.8\.4\.4|9\.9\.9\.9|223\.5\.5\.5|114\.114\.114\.114)$/.test(ip)) {
        return true;
      }
      return false;
    },
  },
  {
    id: "email",
    label: "邮箱地址",
    severity: "warn",
    re: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/g,
    allow: (m) => {
      const hit = m[0];
      if (EMAIL_EXT.test(hit)) return true; // 128x128@2x.png 这种
      const domain = hit.slice(hit.lastIndexOf("@") + 1);
      // 代理串里的 user:pass@127.0.0.1:7890，不是邮箱
      if (/^\d{1,3}(?:\.\d{1,3}){3}$/.test(domain)) return true;
      return EMAIL_DOMAIN_OK.test(domain) || /noreply/i.test(hit);
    },
  },
  {
    id: "steamid64",
    label: "真实 SteamID64（仅提示，工坊作者 ID 本身是公开信息）",
    severity: "warn",
    re: /\b7656119\d{10}\b/g,
    allow: (m) => /^(?:7656119800000000\d|7656119\d*0{6,})$/.test(m[0]), // 76561198000000000 这类明显是假 ID
  },
];

/** 按文件名/路径直接判死的东西（不等读内容） */
const PATH_RULES = [
  { id: "dotenv", re: /(^|\/)\.env($|\.)/, label: ".env 环境变量文件" },
  { id: "private-key-file", re: /\.(pem|p12|pfx|key|jks|keystore|ppk)$/i, label: "密钥文件" },
  { id: "ssh-key", re: /(^|\/)id_(?:rsa|dsa|ecdsa|ed25519)(?:\.|$)/, label: "SSH 私钥" },
  { id: "backup", re: /\.(bak|orig|swp|swo|tmp|log)$/i, label: "备份 / 临时文件" },
  { id: "game-asset", re: /\.(vpk|vtf|vmt|vvd|mdl)$/i, label: "游戏资源二进制" },
  { id: "local-config", re: /(^|\/)settings\.json$/, label: "本地设置（可能含密钥）" },
  { id: "ignored-dir", re: /(^|\/)(?:node_modules|target|dist|\.demo[^/]*)\//, label: "应当被忽略的目录" },
];

const C = process.stdout.isTTY
  ? { red: "\x1b[31m", yellow: "\x1b[33m", green: "\x1b[32m", dim: "\x1b[2m", bold: "\x1b[1m", off: "\x1b[0m" }
  : { red: "", yellow: "", green: "", dim: "", bold: "", off: "" };

function git(args, opts = {}) {
  return execFileSync("git", args, { maxBuffer: 64 * 1024 * 1024, ...opts });
}

function repoRoot() {
  try {
    return git(["rev-parse", "--show-toplevel"]).toString().trim();
  } catch {
    console.error("不在 Git 仓库里，没法检查。");
    process.exit(2);
  }
}

function listFiles(mode) {
  const args = mode === "all" ? ["ls-files", "-z"] : ["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"];
  const out = git(args).toString();
  return out.split("\0").filter(Boolean);
}

function readStaged(path) {
  return git(["show", `:${path}`], { stdio: ["ignore", "pipe", "ignore"] });
}

function readWorktree(root, path) {
  try {
    return readFileSync(join(root, path));
  } catch {
    return null;
  }
}

function isBinary(buf) {
  const n = Math.min(buf.length, BINARY_PROBE);
  for (let i = 0; i < n; i += 1) if (buf[i] === 0) return true;
  return false;
}

function mask(text) {
  const s = text.replace(/\s+/g, " ").trim();
  if (s.length <= 12) return "***";
  return `${s.slice(0, 4)}…${s.slice(-4)}`;
}

function waiverFor(lines, index) {
  const self = lines[index];
  const prev = index > 0 ? lines[index - 1] : "";
  const m = /privacy-scan:\s*ignore\s+([a-z0-9-]+)/i.exec(self) || /privacy-scan:\s*ignore\s+([a-z0-9-]+)/i.exec(prev);
  return m ? m[1].toLowerCase() : null;
}

function scanText(path, text) {
  const findings = [];
  const lines = text.split(/\r?\n/);
  if (lines.slice(0, 10).some((l) => /privacy-scan:\s*ignore-file/i.test(l))) {
    return { findings, skipped: true };
  }

  lines.forEach((line, i) => {
    if (!line || line.length > 4000) return;
    const waived = waiverFor(lines, i);
    for (const rule of RULES) {
      if (waived === rule.id) continue;
      for (const m of line.matchAll(rule.re)) {
        if (rule.allow && rule.allow(m)) continue;
        findings.push({
          file: path,
          line: i + 1,
          rule: rule.id,
          label: rule.label,
          severity: rule.severity,
          hint: rule.hint,
          sample: rule.sensitive ? mask(m[0]) : m[0].replace(/\s+/g, " ").slice(0, 120),
          context: line.trim().slice(0, 140),
        });
      }
    }
  });

  return { findings, skipped: false };
}

function main() {
  const argv = process.argv.slice(2);
  if (argv.includes("--help") || argv.includes("-h")) {
    console.log(
      [
        "用法：node scripts/privacy-scan.mjs [--staged|--all|--list]",
        "",
        "  --staged  只扫暂存区（默认，pre-commit 钩子用）",
        "  --all     扫所有被追踪的文件",
        "  --list    只打印待扫文件清单",
        "",
        "命中 block 级规则会以退出码 1 结束，钩子据此放弃提交。",
      ].join("\n"),
    );
    return;
  }

  const root = repoRoot();
  const mode = argv.includes("--all") ? "all" : "staged";
  const files = listFiles(mode);

  if (argv.includes("--list")) {
    console.log(files.join("\n"));
    console.log(`\n共 ${files.length} 个文件（${mode === "all" ? "全部追踪文件" : "暂存区"}）`);
    return;
  }

  const findings = [];
  const skippedFiles = [];
  let scanned = 0;

  for (const path of files) {
    const pathHit = PATH_RULES.find((r) => r.re.test(path));
    if (pathHit) {
      findings.push({
        file: path,
        line: 0,
        rule: pathHit.id,
        label: pathHit.label,
        severity: "block",
        hint: "加进 .gitignore 并 git rm --cached",
        sample: path,
        context: path,
      });
      continue;
    }

    let buf;
    try {
      buf = mode === "all" ? readWorktree(root, path) : readStaged(path);
    } catch {
      // 工作区里被删掉 / 子模块之类，跳过
      continue;
    }
    if (!buf || buf.length === 0) continue;
    if (buf.length > MAX_BYTES || isBinary(buf)) continue;

    scanned += 1;
    const res = scanText(path, buf.toString("utf8"));
    if (res.skipped) skippedFiles.push(path);
    findings.push(...res.findings);
  }

  // 提示级去重：同一文件里同一个值只报一次，否则测试夹具里的假 IP 能刷满屏
  const seen = new Set();
  const unique = findings.filter((f) => {
    if (f.severity !== "warn") return true;
    const key = `${f.file}|${f.rule}|${f.sample}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });

  const blocks = unique.filter((f) => f.severity === "block");
  const warns = unique.filter((f) => f.severity === "warn");

  if (blocks.length === 0 && warns.length === 0) {
    console.log(`${C.green}✔ 隐私检查通过${C.off} ${C.dim}扫了 ${scanned} 个文本文件${C.off}`);
    if (skippedFiles.length) console.log(`${C.dim}  跳过（ignore-file）：${skippedFiles.join("、")}${C.off}`);
    return;
  }

  if (blocks.length) {
    console.log(`${C.red}${C.bold}✖ 发现 ${blocks.length} 处隐私内容，已放弃本次提交${C.off}\n`);
    for (const f of blocks) {
      const where = f.line ? `${f.file}:${f.line}` : f.file;
      console.log(`  ${C.red}${where}${C.off}  ${C.bold}[${f.rule}]${C.off} ${f.label}`);
      console.log(`      ${C.dim}命中：${f.sample}${C.off}`);
      if (f.line && f.context && f.context !== f.sample) console.log(`      ${C.dim}原文：${f.context}${C.off}`);
      if (f.hint) console.log(`      ${C.dim}建议：${f.hint}${C.off}`);
    }
    console.log();
  }

  if (warns.length) {
    console.log(`${C.yellow}⚠ ${warns.length} 处提示（不阻断，请自行确认）${C.off}`);
    for (const f of warns) {
      const where = f.line ? `${f.file}:${f.line}` : f.file;
      console.log(`  ${C.dim}${where}  [${f.rule}] ${f.label} → ${f.sample}${C.off}`);
    }
    console.log();
  }

  if (skippedFiles.length) console.log(`${C.dim}跳过（ignore-file）：${skippedFiles.join("、")}${C.off}`);

  if (blocks.length) {
    console.log(`${C.dim}处理干净后重新 git add 即可。确实要强制提交：git commit --no-verify${C.off}`);
    process.exit(1);
  }
}

main();
