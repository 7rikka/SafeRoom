<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, toMessage } from "@/api";
import Icon from "@/components/Icon.vue";
import { useToast } from "@/composables/useToast";
import { previewGain } from "@/composables/useMediaVolume";
import { copyText } from "@/utils";
import type { ItemCatalog, ItemDetail, ItemSourceFile, ItemSummary, WeaponSound, SoundWave } from "@/types";

/**
 * 工具箱「物品档案」：浏览官方全部物品脚本（枪械 / 近战 / 医疗 / 投掷物 / 可搬运物品 / 感染者攻击）
 * 的脚本参数与关联声音，仿照质检弹窗里的「武器」页签做试听。
 *
 * 数据都在后端 `item_catalog` / `item_detail`（读官方 VPK 与散装 scripts）；试听走
 * `item_sound`（返回 data URL），解码后用 Web Audio 按射击循环排程：枪械按
 * max(CycleTime, 装填 / 开火动画时长) 连发并跟播拉栓 / 装填动作音，近战按 refire_delay
 * 连挥，其余物品逐条或单次试听。
 */

const toast = useToast();
const emit = defineEmits<{
  (e: "open-vpk", payload: { vpk: string; entry: string }): void;
}>();

/* ---------------- 目录与选中 ---------------- */

const catalog = ref<ItemCatalog | null>(null);
const catalogLoading = ref(false);
const catalogError = ref("");
const category = ref("all");
const query = ref("");
const selectedKey = ref("");

const detail = ref<ItemDetail | null>(null);
const detailLoading = ref(false);
const detailError = ref("");
let catalogSeq = 0;
let detailSeq = 0;

const categories = computed(() => {
  const c = catalog.value;
  if (!c) return [];
  return [
    { key: "all", label: "全部", count: c.total },
    ...c.categories,
  ];
});

const visibleItems = computed<ItemSummary[]>(() => {
  const list = catalog.value?.items ?? [];
  const cat = category.value;
  const q = query.value.trim().toLowerCase();
  return list.filter((it) => {
    if (cat !== "all" && it.category !== cat) return false;
    if (!q) return true;
    return (
      it.name.toLowerCase().includes(q) ||
      it.printName.toLowerCase().includes(q) ||
      it.script.toLowerCase().includes(q) ||
      it.key.toLowerCase().includes(q) ||
      it.tags.some((t) => t.toLowerCase().includes(q))
    );
  });
});

/** 列表按分类分组（只有「全部」时才插分类标题；选了单个分类列表里就不再重复标题） */
const listGroups = computed(() => {
  const out: Array<{ key: string; label: string; items: ItemSummary[] }> = [];
  for (const it of visibleItems.value) {
    let g = out.find((x) => x.key === it.category);
    if (!g) {
      g = { key: it.category, label: it.categoryLabel, items: [] };
      out.push(g);
    }
    g.items.push(it);
  }
  return out;
});

async function loadCatalog() {
  const seq = ++catalogSeq;
  catalogLoading.value = true;
  catalogError.value = "";
  try {
    const res = await api.itemCatalog();
    if (seq !== catalogSeq) return;
    catalog.value = res;
    // 默认选中 M16（最常用），没有就选第一把
    if (!selectedKey.value && res.items.length) {
      const prefer = res.items.find((i) => i.key === "weapon_rifle") ?? res.items[0];
      selectedKey.value = prefer.key;
    }
  } catch (e) {
    if (seq !== catalogSeq) return;
    catalogError.value = toMessage(e);
  } finally {
    if (seq === catalogSeq) catalogLoading.value = false;
  }
}

async function loadDetail(key: string) {
  if (!key) {
    detail.value = null;
    return;
  }
  const seq = ++detailSeq;
  detailLoading.value = true;
  detailError.value = "";
  try {
    const res = await api.itemDetail(key);
    if (seq !== detailSeq) return;
    detail.value = res;
  } catch (e) {
    if (seq !== detailSeq) return;
    detail.value = null;
    detailError.value = toMessage(e);
  } finally {
    if (seq === detailSeq) detailLoading.value = false;
  }
}

function pickItem(key: string) {
  if (selectedKey.value === key) return;
  selectedKey.value = key;
}

watch(selectedKey, (key) => {
  stopPlayback();
  playHint.value = "";
  shotCount.value = 5;
  void loadDetail(key);
});

/** 点官方原版数据文件：在 VPK 预览里打开对应包并定位条目；散装文件只能复制路径 */
async function openSourceFile(f: ItemSourceFile) {
  if (f.vpk && f.entry) {
    emit("open-vpk", { vpk: f.vpk, entry: f.entry });
    return;
  }
  const ok = await copyText(f.path);
  if (ok) toast.success("散装文件路径已复制");
  else toast.error("复制失败");
}

/* ---------------- 声音与试听数据 ---------------- */

const ROLE_LABEL: Record<string, string> = {
  fire: "开火 / 使用",
  use: "使用",
  reload: "换弹 / 上膛",
  miss: "挥空",
  hit: "命中",
  deploy: "切枪 / 取出",
  zoom: "开镜",
  other: "其它",
};

const ROLE_ORDER = ["fire", "use", "reload", "miss", "hit", "deploy", "zoom", "other"];

const itemCategory = computed(() => detail.value?.category ?? "");

/** 关联声音分组与试听按钮：按物品类别改措辞，枪械以外不用「切枪」 */
function roleLabel(role: string): string {
  if (role === "fire") {
    if (itemCategory.value === "gun") return "开火";
    if (itemCategory.value === "throw") return "投掷";
    if (itemCategory.value === "heal") return "使用";
  }
  if (role === "deploy") {
    if (itemCategory.value === "gun") return "切枪";
    if (itemCategory.value === "melee") return "拔出";
    return "取出";
  }
  return ROLE_LABEL[role] ?? role;
}

const deployLabel = computed(() => roleLabel("deploy"));

function playable(s: WeaponSound): boolean {
  return !s.missing && s.waves.some((w) => w.source !== "missing");
}

function waveName(path: string): string {
  const i = path.lastIndexOf("/");
  return i >= 0 ? path.slice(i + 1) : path;
}

const fireOptions = computed<WeaponSound[]>(() =>
  (detail.value?.sounds ?? []).filter((s) => s.role === "fire" && playable(s)),
);

/** 用户手动挑的主声音（按物品 key 记）；没挑过就用 SoundData 的 single_shot，其次第一个可播的开火声 */
const firePick = ref<Record<string, string>>({});

const fireSound = computed<WeaponSound | null>(() => {
  const opts = fireOptions.value;
  if (!opts.length) return null;
  const picked = detail.value ? firePick.value[detail.value.key] : "";
  const hit = picked ? opts.find((s) => s.event === picked) : undefined;
  return hit ?? opts.find((s) => s.key === "single_shot") ?? opts[0];
});

function pickFire(event: string) {
  if (!detail.value) return;
  firePick.value = { ...firePick.value, [detail.value.key]: event };
}

const missSound = computed<WeaponSound | null>(() => {
  const list = (detail.value?.sounds ?? []).filter((s) => s.role === "miss" && playable(s));
  return list.find((s) => s.key === "melee_miss") ?? list[0] ?? null;
});

const reloadSounds = computed<WeaponSound[]>(() =>
  (detail.value?.sounds ?? []).filter((s) => s.role === "reload" && playable(s)),
);
const useSounds = computed<WeaponSound[]>(() =>
  (detail.value?.sounds ?? []).filter((s) => s.role === "use" && playable(s)),
);
/** 电击器的充电音，用于在「电击除颤」之前按顺序连播 */
const useStartSound = computed<WeaponSound | null>(
  () => useSounds.value.find((s) => s.event.toLowerCase().endsWith(".usestart")) ?? null,
);
const deploySounds = computed<WeaponSound[]>(() =>
  (detail.value?.sounds ?? []).filter((s) => s.role === "deploy" && playable(s)),
);
const zoomSounds = computed<WeaponSound[]>(() =>
  (detail.value?.sounds ?? []).filter((s) => s.role === "zoom" && playable(s)),
);

/** 逐条试听区按角色分组 */
const soundGroups = computed(() =>
  ROLE_ORDER.map((role) => ({
    role,
    label: roleLabel(role),
    items: (detail.value?.sounds ?? []).filter((s) => s.role === role),
  })).filter((g) => g.items.length > 0),
);

const cycleKind = computed(() => detail.value?.cycleKind ?? "other");
const isGun = computed(() => cycleKind.value === "gun");
const isMelee = computed(() => cycleKind.value === "melee");
/** 感染者攻击：脚本 SoundData 是占位事件，真实爪击声由引擎事件播放 */
const isClaw = computed(() => detail.value?.category === "claw");
/** 爪击分开试听：挥空、命中各一个按钮（坦克为重拳、击倒重击） */
const clawPlayButtons = computed<Array<{ label: string; sound: WeaponSound }>>(() => {
  if (!isClaw.value) return [];
  const all = (detail.value?.sounds ?? []).filter(playable);
  const find = (name: string) => all.find((s) => s.event.toLowerCase() === name);
  const pairs =
    detail.value?.key === "weapon_tank_claw"
      ? [
          { label: "重拳命中", name: "hulkzombie.punch" },
          { label: "击倒重击", name: "hulkzombie.punchincap" },
        ]
      : [
          { label: "挥空", name: "playerzombie.attackmiss" },
          { label: "命中", name: "playerzombie.attackhit" },
        ];
  return pairs.flatMap(({ label, name }) => {
    const sound = find(name);
    return sound ? [{ label, sound }] : [];
  });
});
/** 电锯：没有单次开火 / 挥击事件，改用「启动 → 怠速 → 全速锯切 → 熄火」预设流程 */
const isChainsaw = computed(
  () => detail.value?.key === "weapon_chainsaw" || detail.value?.key === "melee/chainsaw",
);
const autoReload = computed(() => !!detail.value?.fireCycle?.autoReload);

/** 主试听按钮要播的声音：枪械 = 开火声，近战 = 挥空声，物品 = 使用声（开火角色） */
const primarySound = computed<WeaponSound | null>(() => {
  if (isGun.value || cycleKind.value === "item") return fireSound.value ?? useSounds.value[0] ?? null;
  if (isMelee.value) return missSound.value;
  return null;
});

/** 有没有任何整体试听按钮（开火 / 连挥 / 使用 / 换弹 / 切枪 / 开镜）；没有就提示逐条点 wave */
const hasAnyAction = computed(() => {
  if (!detail.value) return false;
  if (isClaw.value) return clawPlayButtons.value.length > 0;
  return !!(
    isChainsaw.value ||
    primarySound.value ||
    reloadSounds.value.length ||
    deploySounds.value.length ||
    zoomSounds.value.length
  );
});

/** 字段里取数字（clip_size / refire_delay 等） */
function fieldNumber(d: ItemDetail | null, keyLower: string): number | null {
  if (!d) return null;
  for (const g of d.groups) {
    for (const f of g.fields) {
      if (f.key.toLowerCase() === keyLower) {
        const n = Number.parseFloat(f.value);
        return Number.isFinite(n) ? n : null;
      }
    }
  }
  return null;
}

const clipSize = computed(() => {
  const n = fieldNumber(detail.value, "clip_size");
  return n != null && n > 0 ? Math.round(n) : 0;
});

const shotCount = ref(5);
const shotPresets = computed(() => {
  const out = [1, 3, 5, 10].map((n) => ({ n, label: `${n} 发` }));
  if (isMelee.value) {
    return [1, 3, 5, 10].map((n) => ({ n, label: `${n} 次` }));
  }
  const clip = clipSize.value;
  if (clip > 0 && clip <= 150 && !out.some((p) => p.n === clip)) {
    out.push({ n: clip, label: `整匣 ${clip} 发` });
  }
  return out;
});

function setShotCount(e: Event) {
  const input = e.target as HTMLInputElement;
  const n = Number.parseFloat(input.value);
  const fixed = n == null || !Number.isFinite(n) ? 5 : Math.max(1, Math.min(150, Math.round(n)));
  shotCount.value = fixed;
  input.value = String(fixed);
}

const rateText = computed(() => {
  const d = detail.value;
  if (!d) return "";
  const sec = d.cycleSec;
  if (isGun.value && sec != null && sec > 0) {
    const rpm = Math.round(60 / sec);
    if (autoReload.value) return `单发装填 · 约 ${rpm} 发/分（间隔 ${sec} 秒）`;
    return `${rpm} 发/分 · 间隔 ${sec} 秒`;
  }
  if (isMelee.value && sec != null && sec > 0) return `挥击间隔 ${sec} 秒`;
  if (cycleKind.value === "item") return "单次使用";
  return "";
});

const rateTitle = computed(() => {
  const d = detail.value;
  if (!d) return "";
  if (autoReload.value) {
    return `单发装填：每发后都要装填（约 ${d.fireCycle?.interval} 秒），脚本 CycleTime 只是最小间隔`;
  }
  if (isGun.value) return "按脚本的射击间隔（CycleTime）连发";
  if (isMelee.value) return "按脚本的 refire_delay 连续挥击";
  return "";
});

/** 射击循环里的动作事件 → 对应的可播声音（优先同名，其次按后缀匹配） */
function cycleActionSound(info: ItemDetail, event: string): WeaponSound | null {
  const low = event.toLowerCase();
  const exact = info.sounds.find((s) => s.event.toLowerCase() === low && playable(s));
  if (exact) return exact;
  const suffix = low.includes(".") ? low.slice(low.lastIndexOf(".") + 1) : low;
  return info.sounds.find((s) => playable(s) && s.event.toLowerCase().endsWith(`.${suffix}`)) ?? null;
}

/* ---------------- Web Audio 试听引擎 ---------------- */

let audioCtx: AudioContext | null = null;
let masterGain: GainNode | null = null;
const activeSources = new Set<AudioBufferSourceNode>();
const pendingSleeps = new Set<() => void>();
let runToken = 0;

const soundBuffers = new Map<string, AudioBuffer>();
const soundBufferPending = new Map<string, Promise<AudioBuffer>>();
const soundUrlCache = new Map<string, string>();
const soundUrlPending = new Map<string, Promise<string>>();
const audibleEndCache = new WeakMap<AudioBuffer, number>();

const playing = ref(false);
const playingLabel = ref("");
const playHint = ref("");

function getCtx(): AudioContext | null {
  try {
    if (audioCtx && audioCtx.state === "closed") {
      audioCtx = null;
      masterGain = null;
    }
    if (!audioCtx) {
      const AC: typeof AudioContext | undefined =
        window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!AC) return null;
      audioCtx = new AC();
    }
    if (audioCtx.state === "suspended") void audioCtx.resume().catch(() => {});
    return audioCtx;
  } catch {
    return null;
  }
}

function getMaster(ctx: AudioContext): GainNode {
  if (!masterGain || masterGain.context !== ctx) {
    masterGain = ctx.createGain();
    masterGain.connect(ctx.destination);
  }
  return masterGain;
}

function withTimeout<T>(p: Promise<T>, ms: number, label = "超时"): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let done = false;
    const timer = window.setTimeout(() => {
      if (done) return;
      done = true;
      reject(new Error(label));
    }, ms);
    p.then(
      (v) => {
        if (done) return;
        done = true;
        window.clearTimeout(timer);
        resolve(v);
      },
      (e) => {
        if (done) return;
        done = true;
        window.clearTimeout(timer);
        reject(e);
      },
    );
  });
}

function loadSoundUrl(path: string): Promise<string> {
  const hit = soundUrlCache.get(path);
  if (hit) return Promise.resolve(hit);
  let p = soundUrlPending.get(path);
  if (!p) {
    p = withTimeout(api.itemSound(path), 8000, "读取音效超时")
      .then((url) => {
        soundUrlCache.set(path, url);
        soundUrlPending.delete(path);
        return url;
      })
      .catch((err) => {
        soundUrlPending.delete(path);
        throw err;
      });
    soundUrlPending.set(path, p);
  }
  return p;
}

function loadSoundBuffer(path: string): Promise<AudioBuffer> {
  const hit = soundBuffers.get(path);
  if (hit) return Promise.resolve(hit);
  let p = soundBufferPending.get(path);
  if (!p) {
    p = withTimeout(loadSoundUrl(path), 8000, "读取音效超时")
      .then((url) => fetch(url))
      .then((res) => res.arrayBuffer())
      .then((buf) => {
        const ctx = getCtx();
        if (!ctx) throw new Error("no AudioContext");
        return withTimeout(ctx.decodeAudioData(buf), 6000, "解码超时");
      })
      .then((decoded) => {
        soundBuffers.set(path, decoded);
        soundBufferPending.delete(path);
        return decoded;
      })
      .catch((err) => {
        soundBufferPending.delete(path);
        throw err;
      });
    soundBufferPending.set(path, p);
  }
  return p;
}

/** 缓冲区实际有声终点（秒）：裁掉 wav 尾部的静音（阈值取峰值 0.1% 与 -60 dBFS 的较大者） */
function audibleEnd(buf: AudioBuffer): number {
  const cached = audibleEndCache.get(buf);
  if (cached != null) return cached;
  let end = buf.duration;
  try {
    const n = buf.length;
    const chans: Float32Array[] = [];
    let peak = 0;
    for (let c = 0; c < buf.numberOfChannels; c++) {
      const d = buf.getChannelData(c);
      chans.push(d);
      for (let i = 0; i < n; i++) {
        const v = d[i] < 0 ? -d[i] : d[i];
        if (v > peak) peak = v;
      }
    }
    if (peak > 0.001) {
      const th = Math.max(peak * 0.001, 0.0009);
      let last = -1;
      outer: for (let i = n - 1; i >= 0; i--) {
        for (const d of chans) {
          const v = d[i] < 0 ? -d[i] : d[i];
          if (v > th) {
            last = i;
            break outer;
          }
        }
      }
      if (last >= 0) end = Math.min(buf.duration, (last + 1) / buf.sampleRate + 0.02);
    }
  } catch {
    end = buf.duration;
  }
  audibleEndCache.set(buf, end);
  return end;
}

function waitSourceEnded(src: AudioBufferSourceNode, maxMs: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      pendingSleeps.delete(finish);
      resolve();
    };
    pendingSleeps.add(finish);
    const prev = src.onended;
    src.onended = (ev) => {
      if (prev) prev.call(src, ev);
      finish();
    };
    window.setTimeout(finish, maxMs);
  });
}

function stopPlayback() {
  runToken++;
  for (const s of activeSources) {
    try {
      s.onended = null;
      s.stop();
    } catch {
      // 已经自然播完 / 尚未起播的源忽略
    }
  }
  activeSources.clear();
  for (const wake of [...pendingSleeps]) wake();
  pendingSleeps.clear();
  playing.value = false;
  playingLabel.value = "";
}

function beginPlayback(label: string): number {
  stopPlayback();
  playHint.value = "";
  const token = runToken;
  playing.value = true;
  playingLabel.value = label;
  return token;
}

function finishPlayback(token: number) {
  if (token !== runToken) return;
  playing.value = false;
  playingLabel.value = "";
}

interface DecodedStep {
  buffers: AudioBuffer[];
  /** 相对排程起点（t0）的秒数 */
  at: number;
  /** 到点掐断（相对 t0 的秒数）；null = 放完有声内容 */
  cutAt: number | null;
}

/** 一次排完所有音源，然后等到最晚结束的那条播完（或超时 / 停止） */
async function scheduleDecoded(ctx: AudioContext, steps: DecodedStep[], token: number): Promise<void> {
  if (!steps.length) return;
  const master = getMaster(ctx);
  master.gain.value = previewGain();
  const fade = 0.006;
  const lead = 0.03;
  const t0 = ctx.currentTime + lead;
  let lastSrc: AudioBufferSourceNode | null = null;
  let lastEnd = 0;

  for (const st of steps) {
    if (token !== runToken) return;
    const src = ctx.createBufferSource();
    const buf = st.buffers[Math.floor(Math.random() * st.buffers.length)];
    src.buffer = buf;
    const gain = ctx.createGain();
    src.connect(gain);
    gain.connect(master);
    const when = t0 + st.at;
    gain.gain.setValueAtTime(1, when);
    activeSources.add(src);
    src.onended = () => activeSources.delete(src);
    src.start(when);
    let end: number;
    if (st.cutAt != null) {
      const cut = t0 + st.cutAt;
      if (cut - when > fade * 2) {
        gain.gain.setValueAtTime(1, cut - fade);
        gain.gain.linearRampToValueAtTime(0, cut);
      }
      src.stop(cut);
      end = cut;
    } else {
      end = when + audibleEnd(buf);
      src.stop(end);
    }
    if (end >= lastEnd) {
      lastEnd = end;
      lastSrc = src;
    }
  }
  if (!lastSrc) return;
  const tailMs = Math.min(30000, Math.max(1000, Math.round((lastEnd - ctx.currentTime + 0.35) * 1000)));
  await waitSourceEnded(lastSrc, tailMs);
}

/** 把「声音 + 时间点」步骤解码成可排程的条目（可能因 token 失效中途放弃） */
async function decodeSteps(
  steps: Array<{ sound: WeaponSound; at: number; cutAt: number | null }>,
  token: number,
): Promise<DecodedStep[]> {
  const out: DecodedStep[] = [];
  for (const st of steps) {
    if (token !== runToken) return [];
    const waves = st.sound.waves.filter((w) => w.source !== "missing");
    if (!waves.length) continue;
    const bufs: AudioBuffer[] = [];
    for (const w of waves) {
      if (token !== runToken) return [];
      try {
        bufs.push(await loadSoundBuffer(w.path));
      } catch {
        // 这条读不到 / 解不了，换下一条
      }
    }
    if (bufs.length) out.push({ buffers: bufs, at: st.at, cutAt: st.cutAt });
  }
  return out;
}

/* ---------------- 试听动作 ---------------- */

/** 开火 / 连挥 / 使用的排程步骤（相对第一发起点的秒数） */
function buildPrimarySteps(d: ItemDetail, sound: WeaponSound, count: number): Array<{ sound: WeaponSound; at: number; cutAt: number | null }> {
  const steps: Array<{ sound: WeaponSound; at: number; cutAt: number | null }> = [];
  const gap = d.cycleSec ?? 0.5;
  if (d.cycleKind === "melee") {
    for (let i = 0; i < count; i++) steps.push({ sound, at: i * gap, cutAt: null });
    return steps;
  }
  if (d.cycleKind !== "gun") {
    steps.push({ sound, at: 0, cutAt: null });
    return steps;
  }
  // 枪械：每发开火后按模型动画时间点跟播拉栓 / 泵动 / 装填动作音（与质检弹窗同一套逻辑）
  const actions = (d.fireCycle?.actions ?? [])
    .map((a) => ({ at: a.at, sound: cycleActionSound(d, a.event) }))
    .filter((a): a is { at: number; sound: WeaponSound } => !!a.sound);
  for (let i = 0; i < count; i++) {
    const at = i * gap;
    steps.push({ sound, at, cutAt: i < count - 1 ? at + gap : null });
    for (const a of actions) {
      if (i < count - 1 && a.at >= gap - 0.005) continue;
      steps.push({ sound: a.sound, at: at + a.at, cutAt: null });
    }
  }
  return steps;
}

async function playPrimary() {
  const d = detail.value;
  const sound = primarySound.value;
  if (!d || !sound) return;
  const count = d.cycleKind === "gun" || d.cycleKind === "melee" ? shotCount.value : 1;
  const label =
    d.cycleKind === "gun"
      ? `开火 × ${count}`
      : d.cycleKind === "melee"
        ? `连挥 × ${count}`
        : `试听「${sound.label}」`;
  const token = beginPlayback(label);
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const steps = buildPrimarySteps(d, sound, count);
    const decoded = await decodeSteps(steps, token);
    if (token !== runToken) return;
    if (!decoded.length) {
      playHint.value = "没读到可播放的音频文件。";
      return;
    }
    await scheduleDecoded(ctx, decoded, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

async function playFireReload() {
  const d = detail.value;
  const sound = primarySound.value;
  if (!d || !sound) return;
  const count = shotCount.value;
  const hasReload = reloadSounds.value.length > 0 && !autoReload.value;
  const token = beginPlayback(hasReload ? `开火 × ${count} → 换弹` : `开火 × ${count}`);
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const steps = buildPrimarySteps(d, sound, count);
    const burst = await decodeSteps(steps, token);
    if (token !== runToken) return;
    if (!burst.length) {
      playHint.value = "没读到可播放的音频文件。";
      return;
    }
    await scheduleDecoded(ctx, burst, token);
    if (token !== runToken || !hasReload) return;
    await sleep(90);
    if (token !== runToken) return;
    // 换弹按顺序逐条播
    const reload = await decodeSequence(reloadSounds.value, token);
    if (token !== runToken || !reload.length) return;
    await scheduleDecoded(ctx, reload, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

/** 先充电再使用（电击器：UseStart → Use） */
async function playUseWithStart() {
  const sound = primarySound.value;
  const start = useStartSound.value;
  if (!sound || !start) return;
  const label = `充电 + ${sound.label}`;
  const token = beginPlayback(label);
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const steps = await decodeSequence([start, sound], token);
    if (token !== runToken) return;
    if (!steps.length) {
      playHint.value = "没读到可播放的音频文件。";
      return;
    }
    await scheduleDecoded(ctx, steps, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

/** 爪击单独试听：挥空 / 命中（坦克为重拳 / 击倒重击） */
async function playClawOne(sound: WeaponSound, label: string) {
  const token = beginPlayback(label);
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const steps = await decodeSequence([sound], token);
    if (token !== runToken) return;
    if (!steps.length) {
      playHint.value = "没读到可播放的音频文件。";
      return;
    }
    await scheduleDecoded(ctx, steps, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

/** 电锯预设流程：启动 → 怠速（掐断循环）→ 全速锯切（掐断循环）+ 锯切血肉 → 熄火 */
async function playChainsawPreset() {
  const d = detail.value;
  if (!d) return;
  const find = (name: string) =>
    d.sounds.find((s) => s.event.toLowerCase() === name.toLowerCase() && playable(s)) ?? null;
  const start = find("Chainsaw.Start");
  const idle = find("Chainsaw.Idle");
  const full = find("Chainsaw.FullThrottle");
  const gore = find("Chainsaw.Gore");
  const stop = find("Chainsaw.Stop") ?? find("Chainsaw.Die");
  const steps: Array<{ sound: WeaponSound; at: number; cutAt: number | null }> = [];
  if (start) steps.push({ sound: start, at: 0, cutAt: null });
  if (idle) steps.push({ sound: idle, at: 2.0, cutAt: 4.5 });
  if (full) steps.push({ sound: full, at: 4.5, cutAt: 8.0 });
  if (gore) {
    steps.push({ sound: gore, at: 5.0, cutAt: null });
    steps.push({ sound: gore, at: 6.6, cutAt: null });
  }
  if (stop) steps.push({ sound: stop, at: 8.0, cutAt: null });
  if (!steps.length) return;
  const token = beginPlayback("启动 → 怠速 → 全速锯切 → 熄火");
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const decoded = await decodeSteps(steps, token);
    if (token !== runToken) return;
    if (!decoded.length) {
      playHint.value = "没读到可播放的音频文件。";
      return;
    }
    await scheduleDecoded(ctx, decoded, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

/** 顺序播放一串声音：每条放完（有声部分）再放下一条，中间留 30ms 间隔 */
async function decodeSequence(sounds: WeaponSound[], token: number): Promise<DecodedStep[]> {
  const out: DecodedStep[] = [];
  let cursor = 0;
  for (const s of sounds) {
    if (token !== runToken) return [];
    const waves = s.waves.filter((w) => w.source !== "missing");
    if (!waves.length) continue;
    const bufs: AudioBuffer[] = [];
    for (const w of waves) {
      if (token !== runToken) return [];
      try {
        bufs.push(await loadSoundBuffer(w.path));
      } catch {
        // 跳过坏文件
      }
    }
    if (!bufs.length) continue;
    out.push({ buffers: bufs, at: cursor, cutAt: null });
    const dur = Math.max(...bufs.map((b) => audibleEnd(b)));
    cursor += dur + 0.03;
  }
  return out;
}

/** 可被 stopPlayback 立即唤醒的延时 */
function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      pendingSleeps.delete(finish);
      window.clearTimeout(timer);
      resolve();
    };
    const timer = window.setTimeout(finish, ms);
    pendingSleeps.add(finish);
  });
}

async function playRole(kind: "reload" | "deploy" | "zoom") {
  const list = kind === "reload" ? reloadSounds.value : kind === "deploy" ? deploySounds.value : zoomSounds.value;
  if (!list.length) return;
  const token = beginPlayback(roleLabel(kind));
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const steps = await decodeSequence(list, token);
    if (token !== runToken) return;
    if (!steps.length) {
      playHint.value = `没读到可播放的${roleLabel(kind)}音频文件。`;
      return;
    }
    await scheduleDecoded(ctx, steps, token);
  } catch (e) {
    if (token === runToken) playHint.value = `试听失败：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

/** 逐条试听：点某条声音的某个 wave 单独播放 */
async function playWave(sound: WeaponSound, wave: SoundWave) {
  if (sound.missing || wave.source === "missing") return;
  const token = beginPlayback(`试听「${sound.label}」`);
  try {
    const ctx = getCtx();
    if (!ctx) return;
    const buf = await loadSoundBuffer(wave.path);
    if (token !== runToken) return;
    await scheduleDecoded(ctx, [{ buffers: [buf], at: 0, cutAt: null }], token);
  } catch (e) {
    if (token === runToken) playHint.value = `「${sound.event}」的音频文件读不到：${toMessage(e)}`;
  } finally {
    finishPlayback(token);
  }
}

onMounted(() => {
  void loadCatalog();
});

onBeforeUnmount(() => {
  stopPlayback();
  if (audioCtx) {
    const ctx = audioCtx;
    audioCtx = null;
    masterGain = null;
    void ctx.close().catch(() => {});
  }
});
</script>

<template>
  <div class="wr">
    <!-- 左：物品目录 -->
    <div class="card wr-card wr-side">
      <div class="wr-head">
        <h2>物品档案</h2>
        <span v-if="catalog" class="wr-total mono">{{ catalog.total }} 项</span>
      </div>
      <p class="wr-lead">
        官方物品脚本一览：枪械、近战武器、医疗 / 辅助物品、投掷物与可搬运物品。
        点开右侧查看全部脚本参数、关联声音并试听。
      </p>

      <div v-if="catalogError" class="wr-empty is-error">
        <Icon name="alert" :size="15" />
        <span>{{ catalogError }}</span>
        <button class="wr-link" @click="loadCatalog">重试</button>
      </div>

      <div v-else-if="catalog && !catalog.gameDir" class="wr-empty">
        <Icon name="info" :size="17" />
        <p class="wr-empty-title">还没有定位到游戏目录，物品档案是空的</p>
        <p class="wr-empty-hint">在「设置」里选好 Left 4 Dead 2 的游戏目录后重启应用，这里才能读取官方脚本。</p>
      </div>

      <div v-else-if="catalogLoading && !catalog" class="wr-empty">
        <Icon name="info" :size="17" />
        <p class="wr-empty-title">正在整理官方物品脚本…</p>
      </div>

      <template v-else-if="catalog">
        <div class="wr-cats" role="group" aria-label="物品分类">
          <button
            v-for="c in categories"
            :key="c.key"
            class="wr-cat"
            :class="{ active: category === c.key }"
            :title="`只看${c.label}（${c.count} 项）`"
            @click="category = c.key"
          >
            <span>{{ c.label }}</span>
            <i class="mono">{{ c.count }}</i>
          </button>
        </div>

        <label class="wr-search">
          <Icon name="search" :size="13" />
          <input
            v-model="query"
            type="text"
            spellcheck="false"
            autocomplete="off"
            placeholder="搜索名称 / 英文名 / 脚本"
          />
          <button v-if="query" class="wr-icon-btn" type="button" title="清空关键字" @click="query = ''">
            <Icon name="x" :size="11" />
          </button>
        </label>

        <div class="wr-list">
          <div v-if="visibleItems.length === 0" class="wr-empty-mini">
            <Icon name="info" :size="15" />
            <span>没有符合条件的物品</span>
          </div>
          <template v-for="g in listGroups" :key="g.key">
            <div class="wr-list-group">{{ g.label }} <i class="mono">{{ g.items.length }}</i></div>
            <button
              v-for="it in g.items"
              :key="it.key"
              class="wr-item"
              :class="{ active: it.key === selectedKey }"
              :title="`${it.name} · ${it.script}`"
              @click="pickItem(it.key)"
            >
              <span class="wr-item-name">
                <strong>{{ it.name }}</strong>
                <em v-if="it.printName && it.printName.toLowerCase() !== it.name.toLowerCase()">
                  {{ it.printName }}
                </em>
              </span>
              <span class="wr-item-tags">
                <i v-for="t in it.tags" :key="t" class="wr-tag mono">{{ t }}</i>
              </span>
            </button>
          </template>
        </div>
      </template>
    </div>

    <!-- 右：详情 + 试听 -->
    <div class="card wr-card wr-main">
      <div v-if="detailError" class="wr-empty is-error">
        <Icon name="alert" :size="15" />
        <span>{{ detailError }}</span>
        <button class="wr-link" @click="loadDetail(selectedKey)">重试</button>
      </div>

      <div v-else-if="!detail" class="wr-empty">
        <Icon name="info" :size="17" />
        <p class="wr-empty-title">{{ detailLoading ? "正在读取脚本…" : "从左侧选一个物品" }}</p>
      </div>

      <template v-else>
        <!-- 头部 -->
        <div class="wr-detail-head">
          <div class="wr-detail-title">
            <strong>{{ detail.name }}</strong>
            <em v-if="detail.printName && detail.printName.toLowerCase() !== detail.name.toLowerCase()">
              {{ detail.printName }}
            </em>
            <span class="wr-pill">{{ detail.categoryLabel }}</span>
            <i v-for="t in detail.tags" :key="t" class="wr-tag mono">{{ t }}</i>
          </div>
          <span class="wr-detail-sub">
            官方原版数据
            <button
              v-for="f in detail.sourceFiles"
              :key="f.path"
              class="wr-script mono"
              :title="f.vpk ? `在 VPK 预览中打开 ${f.path}` : `散装文件（不在 VPK 内），点击复制路径`"
              @click="openSourceFile(f)"
            >
              {{ f.path }}
              <Icon :name="f.vpk ? 'external' : 'copy'" :size="10" />
            </button>
          </span>
        </div>

        <div class="wr-detail-scroll">
          <!-- 试听 -->
          <section class="wr-sec">
            <div class="wr-sec-head">
              <h3>试听</h3>
              <span v-if="rateText" class="wr-rate" :title="rateTitle">{{ rateText }}</span>
            </div>

            <div v-if="!detail.sounds.length" class="wr-empty-mini">
              <Icon name="info" :size="15" />
              <span>这个物品没有可试听的关联声音（脚本 SoundData 为空，事件表里也没有它的事件族）。</span>
            </div>

            <template v-else>
              <div v-if="fireOptions.length > 1" class="wr-au-row">
                <span class="wr-au-k">主声音</span>
                <div class="wr-chips">
                  <button
                    v-for="f in fireOptions"
                    :key="f.event"
                    class="wr-chip"
                    :class="{ on: (fireSound?.event ?? '') === f.event }"
                    :title="`用 ${f.event} 作为主试听声音`"
                    :disabled="playing"
                    @click="pickFire(f.event)"
                  >
                    {{ f.label }}
                  </button>
                </div>
              </div>

              <div v-if="isGun || isMelee" class="wr-au-row">
                <span class="wr-au-k">{{ isMelee ? "次数" : "枪数" }}</span>
                <input
                  class="wr-shots mono"
                  type="number"
                  min="1"
                  max="150"
                  step="1"
                  :value="shotCount"
                  aria-label="试听次数"
                  @change="setShotCount"
                />
                <div class="wr-chips">
                  <button
                    v-for="p in shotPresets"
                    :key="p.n"
                    class="wr-chip"
                    :class="{ on: shotCount === p.n }"
                    @click="shotCount = p.n"
                  >
                    {{ p.label }}
                  </button>
                </div>
              </div>

              <div class="wr-au-actions">
                <button
                  v-if="isChainsaw"
                  class="btn btn-sm btn-primary"
                  :disabled="playing"
                  title="按游戏实际流程顺序播放：启动 → 怠速 → 全速锯切 → 锯切血肉 → 熄火"
                  @click="playChainsawPreset"
                >
                  预设播放
                </button>
                <button
                  v-if="primarySound"
                  class="btn btn-sm btn-primary"
                  :disabled="playing"
                  @click="playPrimary"
                >
                  {{
                    isGun
                      ? `开火 ${shotCount} 发`
                      : isMelee
                        ? `连挥 ${shotCount} 次`
                        : primarySound.label
                  }}
                </button>
                <button
                  v-if="isGun && primarySound && reloadSounds.length && !autoReload"
                  class="btn btn-sm"
                  :disabled="playing"
                  @click="playFireReload"
                >
                  开火 + 换弹
                </button>
                <button v-if="!isClaw && reloadSounds.length" class="btn btn-sm" :disabled="playing" @click="playRole('reload')">
                  换弹
                </button>
                <button
                  v-for="b in clawPlayButtons"
                  :key="b.label"
                  class="btn btn-sm btn-primary"
                  :disabled="playing"
                  @click="playClawOne(b.sound, b.label)"
                >
                  {{ b.label }}
                </button>
                <button
                  v-if="useStartSound && primarySound?.role === 'use' && primarySound !== useStartSound"
                  class="btn btn-sm"
                  :disabled="playing"
                  @click="playUseWithStart"
                >
                  充电 + {{ primarySound.label }}
                </button>
                <button v-if="!isClaw && deploySounds.length" class="btn btn-sm" :disabled="playing" @click="playRole('deploy')">
                  {{ deployLabel }}
                </button>
                <button v-if="!isClaw && zoomSounds.length" class="btn btn-sm" :disabled="playing" @click="playRole('zoom')">
                  开镜
                </button>
                <button v-if="playing" class="btn btn-sm wr-stop" @click="stopPlayback">
                  <Icon name="pause" :size="11" /> 停止
                </button>
                <span v-if="playing" class="wr-now">{{ playingLabel }}…</span>
                <span v-else-if="playHint" class="wr-hint">{{ playHint }}</span>
              </div>

              <p v-if="!hasAnyAction && !playing" class="wr-hint wr-hint-block">
                这个物品没有整体试听按钮（脚本没有对应的开火 / 使用 / 挥击事件），点下方「关联声音」里每条声音的 wave 逐条试听。
              </p>

              <ul v-if="detail.notes.length" class="wr-notes">
                <li v-for="(n, i) in detail.notes" :key="i">{{ n }}</li>
              </ul>
            </template>
          </section>

          <!-- 关联声音 -->
          <section v-if="detail.sounds.length" class="wr-sec">
            <div class="wr-sec-head">
              <h3>关联声音</h3>
              <span class="wr-count mono">{{ detail.sounds.length }}</span>
            </div>
            <div v-for="g in soundGroups" :key="g.role" class="wr-snd-group">
              <div class="wr-snd-group-label">{{ g.label }} <i class="mono">{{ g.items.length }}</i></div>
              <div v-for="s in g.items" :key="s.event" class="wr-snd">
                <div class="wr-snd-title">
                  <strong>{{ s.label }}</strong>
                  <code class="wr-event">{{ s.event }}</code>
                  <span v-if="s.missing" class="wr-badge is-miss">事件表里找不到定义</span>
                </div>
                <div class="wr-snd-waves">
                  <template v-if="!s.missing && s.waves.length">
                    <button
                      v-for="w in s.waves"
                      :key="w.path"
                      class="wr-wave"
                      :class="{ disabled: w.source === 'missing' }"
                      :disabled="w.source === 'missing' || playing"
                      :title="w.source === 'missing' ? `缺失：${w.path}` : `试听 ${w.path}`"
                      @click="playWave(s, w)"
                    >
                      <Icon name="play" :size="9" />
                      <span class="mono">{{ waveName(w.path) }}</span>
                    </button>
                  </template>
                  <span v-else-if="!s.missing" class="wr-none">没有 wave</span>
                </div>
              </div>
            </div>
          </section>

          <!-- 脚本参数 -->
          <section v-for="g in detail.groups" :key="g.key" class="wr-sec">
            <div class="wr-sec-head">
              <h3>{{ g.label }}</h3>
              <span class="wr-count mono">{{ g.fields.length }}</span>
            </div>
            <div class="wr-fields">
              <div v-for="f in g.fields" :key="f.key" class="wr-field">
                <span class="wr-field-label">{{ f.label }}</span>
                <code class="wr-field-key">{{ f.key }}</code>
                <span class="wr-field-value mono">{{ f.value }}</span>
                <span v-if="f.hint" class="wr-field-hint">{{ f.hint }}</span>
              </div>
            </div>
          </section>
        </div>
      </template>
    </div>
  </div>
</template>

<style scoped>
.wr {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: 300px minmax(0, 1fr);
  gap: 12px;
  align-items: stretch;
}

.wr-card {
  padding: 14px 16px;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.wr-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 6px;
}

.wr-head h2 {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.3px;
}

.wr-total {
  font-size: 10.5px;
  color: var(--text-3);
}

.wr-lead {
  margin-bottom: 10px;
  font-size: 11px;
  line-height: 1.7;
  color: var(--text-3);
  flex-shrink: 0;
}

.wr-cats {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin-bottom: 8px;
  flex-shrink: 0;
}

.wr-cat {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 25px;
  padding: 0 7px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 11px;
  white-space: nowrap;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, color 0.15s;
}

.wr-cat i {
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
}

.wr-cat:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.wr-cat.active {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
}

.wr-cat.active i {
  color: var(--accent-text);
  opacity: 0.8;
}

.wr-search {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 9px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  flex-shrink: 0;
  margin-bottom: 8px;
}

.wr-search:focus-within {
  border-color: var(--accent-line);
}

.wr-search input {
  flex: 1 1 auto;
  min-width: 0;
  border: 0;
  outline: 0;
  background: transparent;
  color: var(--text);
  font-size: 11.5px;
}

.wr-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--text-3);
  cursor: pointer;
}

.wr-icon-btn:hover {
  background: var(--panel);
  color: var(--text);
}

.wr-list {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin: 0 -6px;
  padding: 0 6px 4px;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.wr-list-group {
  display: flex;
  align-items: center;
  gap: 5px;
  margin: 7px 2px 2px;
  font-size: 10.5px;
  color: var(--text-3);
  letter-spacing: 0.3px;
}

.wr-list-group:first-child {
  margin-top: 0;
}

.wr-list-group i {
  font-style: normal;
  opacity: 0.7;
}

.wr-item {
  display: flex;
  flex-direction: column;
  gap: 3px;
  width: 100%;
  padding: 6px 8px;
  border-radius: 8px;
  border: 1px solid transparent;
  background: transparent;
  text-align: left;
  color: var(--text-2);
  cursor: pointer;
  transition: background 0.12s, border-color 0.12s;
}

.wr-item:hover {
  background: var(--panel-2);
  border-color: var(--border);
}

.wr-item.active {
  background: var(--accent-soft);
  border-color: var(--accent-line);
}

.wr-item-name {
  display: flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
}

.wr-item-name strong {
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.wr-item-name em {
  font-style: normal;
  font-size: 10px;
  color: var(--text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.wr-item-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 3px;
}

.wr-tag {
  display: inline-block;
  font-style: normal;
  padding: 0 5px;
  height: 16px;
  line-height: 16px;
  border-radius: 4px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-3);
  font-size: 9.5px;
  white-space: nowrap;
}

/* ---------- 右侧详情 ---------- */

.wr-detail-head {
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding-bottom: 9px;
  margin-bottom: 9px;
  border-bottom: 1px solid var(--border);
  flex-shrink: 0;
}

.wr-detail-title {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
}

.wr-detail-title strong {
  font-size: 15px;
  font-weight: 600;
  color: var(--text);
}

.wr-detail-title em {
  font-style: normal;
  font-size: 11.5px;
  color: var(--text-3);
}

.wr-pill {
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 6px;
  border-radius: 4px;
  border: 1px solid var(--info-line);
  background: var(--info-soft);
  color: var(--info-text);
  font-size: 10px;
  white-space: nowrap;
}

.wr-detail-sub {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  font-size: 10.5px;
  color: var(--text-3);
}

.wr-script {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  white-space: nowrap;
  padding: 1px 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 10.5px;
  cursor: pointer;
}

.wr-script:hover {
  border-color: var(--border-strong);
  color: var(--text);
}

.wr-detail-scroll {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin: 0 -8px;
  padding: 0 8px 6px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.wr-sec {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.wr-sec-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
}

.wr-sec-head h3 {
  font-size: 12px;
  font-weight: 600;
  color: var(--text);
  letter-spacing: 0.3px;
}

.wr-count {
  font-size: 10px;
  color: var(--text-3);
}

.wr-rate {
  font-size: 11px;
  color: var(--accent-text);
  cursor: help;
}

/* 试听区 */
.wr-au-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.wr-au-k {
  flex: 0 0 44px;
  font-size: 11px;
  color: var(--text-3);
}

.wr-chips {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 4px;
}

.wr-chip {
  display: inline-flex;
  align-items: center;
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  font-size: 10.5px;
  white-space: nowrap;
  cursor: pointer;
  transition: background 0.12s, border-color 0.12s, color 0.12s;
}

.wr-chip:hover:not(:disabled) {
  border-color: var(--border-strong);
  color: var(--text);
}

.wr-chip.on {
  border-color: var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  font-weight: 600;
}

.wr-chip:disabled {
  cursor: default;
  opacity: 0.75;
}

.wr-shots {
  width: 52px;
  height: 26px;
  padding: 0 6px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text);
  font-size: 11.5px;
  text-align: center;
}

.wr-shots:focus {
  outline: 0;
  border-color: var(--accent-line);
}

.wr-au-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 2px;
}

.wr-stop {
  border-color: var(--danger-line, var(--border-strong));
}

.wr-now {
  font-size: 11px;
  color: var(--accent-text);
}

.wr-hint {
  font-size: 11px;
  color: var(--warn-text, var(--text-2));
}

.wr-hint-block {
  margin: 8px 0 0;
  line-height: 1.5;
}

.wr-notes {
  margin: 2px 0 0;
  padding: 7px 10px 7px 24px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
  font-size: 10.5px;
  line-height: 1.75;
  color: var(--text-2);
}

.wr-notes li {
  margin: 0;
}

/* 关联声音 */
.wr-snd-group {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.wr-snd-group-label {
  display: flex;
  align-items: center;
  gap: 5px;
  margin-top: 3px;
  font-size: 10.5px;
  color: var(--text-3);
}

.wr-snd-group-label i {
  font-style: normal;
  opacity: 0.7;
}

.wr-snd {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 6px 9px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--panel-2);
}

.wr-snd-title {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  min-width: 0;
}

.wr-snd-title strong {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text);
}

.wr-event {
  font-family: var(--mono);
  font-size: 10px;
  color: var(--text-3);
  overflow-wrap: anywhere;
}

.wr-badge {
  padding: 0 5px;
  height: 16px;
  line-height: 15px;
  border-radius: 4px;
  font-size: 9.5px;
  border: 1px solid var(--border);
  color: var(--text-3);
}

.wr-badge.is-miss {
  border-color: var(--warn-line);
  background: var(--warn-soft);
  color: var(--warn-text);
}

.wr-snd-waves {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.wr-wave {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--text-2);
  font-size: 10px;
  cursor: pointer;
  transition: border-color 0.12s, color 0.12s, background 0.12s;
}

.wr-wave:hover:not(:disabled) {
  border-color: var(--accent-line);
  color: var(--accent-text);
}

.wr-wave:disabled {
  cursor: default;
  opacity: 0.55;
}

.wr-none {
  font-size: 10px;
  color: var(--text-3);
}

/* 脚本参数 */
.wr-fields {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--panel-2);
  overflow: hidden;
}

.wr-field {
  display: grid;
  grid-template-columns: minmax(96px, 150px) minmax(120px, 1fr) minmax(80px, auto);
  align-items: baseline;
  column-gap: 10px;
  row-gap: 2px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--border);
}

.wr-field:last-child {
  border-bottom: 0;
}

.wr-field-label {
  font-size: 11px;
  color: var(--text-2);
}

.wr-field-key {
  font-family: var(--mono);
  font-size: 10px;
  color: var(--text-3);
  overflow-wrap: anywhere;
}

.wr-field-value {
  font-size: 11px;
  color: var(--text);
  text-align: right;
  overflow-wrap: anywhere;
}

.wr-field-hint {
  grid-column: 1 / -1;
  font-size: 10px;
  line-height: 1.55;
  color: var(--text-3);
}

/* 空态 */
.wr-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 26px 14px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-3);
  flex: 1 1 auto;
}

.wr-empty.is-error {
  flex-direction: row;
  flex-wrap: wrap;
  padding: 10px;
  color: var(--warn-text);
}

.wr-empty-title {
  font-size: 12px;
  color: var(--text-2);
}

.wr-empty-hint {
  max-width: 260px;
  font-size: 10.5px;
  line-height: 1.7;
}

.wr-empty-mini {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 4px;
  font-size: 11px;
  line-height: 1.6;
  color: var(--text-3);
}

.wr-link {
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font-size: 11px;
  text-decoration: underline;
  cursor: pointer;
}

@media (max-width: 1040px) {
  .wr {
    grid-template-columns: 240px minmax(0, 1fr);
  }
}
</style>
