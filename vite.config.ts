import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// Tauri 期望固定端口，端口被占用时直接失败而不是自动切换
const host = process.env.TAURI_DEV_HOST;

// 配置文件自身的目录。原来写 `__dirname`，靠 Vite 把 config 编译成 CJS 才成立；
// Vite 8 的 native configLoader 把 .ts 直接当 ESM 加载，`__dirname` 会变成未定义，
// 官方提示换成 `import.meta.dirname`（Node 20.11+ 提供）。
const root = import.meta.dirname;

// 版本号只有 package.json 一个来源，构建时注入成常量，
// 界面里同步就能读到（不用等 getVersion() 的异步返回）。
const pkg = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8")) as {
  version: string;
};

export default defineConfig(({ command }) => ({
  plugins: [vue()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  resolve: {
    alias: {
      "@": resolve(root, "src"),
      // 打包时把 mock 换成空壳：桌面端 IS_TAURI 恒为 true，假数据永远用不到，
      // 但静态引入会把 3000 行样例文案一起打进安装包。`vite dev` 不动，浏览器
      // 预览（直接开 http://localhost:1420）仍然用真的 mock。
      ...(command === "build" ? { "./mock": resolve(root, "src/mock-stub.ts") } : {}),
    },
  },
  // Tauri 会注入 TAURI_ENV_* 变量
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // src-tauri 由 cargo 自己监听
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: "chrome110",
    // vite 8 起打包器换成 rolldown，压缩器是 oxc；esbuild 不再随 vite 一起装，
    // 写 "esbuild" 会直接报 `transformWithEsbuild` 缺失。
    minify: "oxc",
    sourcemap: false,
    // 五个入口：主界面 + 调试日志窗口 + 脚本比对窗口 + 桌面提醒小窗 + 托盘右键菜单
    rollupOptions: {
      input: {
        main: resolve(root, "index.html"),
        debug: resolve(root, "debug.html"),
        diff: resolve(root, "diff.html"),
        notify: resolve(root, "notify.html"),
        tray: resolve(root, "tray.html"),
      },
      output: {
        // 框架代码单独成块：升级业务代码时这部分哈希不变，安装包内也能少重读。
        // 视图本身按页面拆（App.vue 用异步组件引入），主包只剩框架和公共逻辑。
        manualChunks(id) {
          if (!id.includes("node_modules")) return;
          if (id.includes("@tauri-apps")) return "vendor-tauri";
          if (id.includes("node_modules/vue") || id.includes("@vue")) return "vendor-vue";
          return "vendor";
        },
      },
    },
  },
}));
