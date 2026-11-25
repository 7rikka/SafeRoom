import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// Tauri 期望固定端口，端口被占用时直接失败而不是自动切换
const host = process.env.TAURI_DEV_HOST;

// 版本号只有 package.json 一个来源，构建时注入成常量，
// 界面里同步就能读到（不用等 getVersion() 的异步返回）。
const pkg = JSON.parse(readFileSync(resolve(__dirname, "package.json"), "utf8")) as {
  version: string;
};

export default defineConfig({
  plugins: [vue()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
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
    minify: "esbuild",
    sourcemap: false,
    // 四个入口：主界面 + 调试日志窗口 + 桌面提醒小窗 + 托盘右键菜单
    rollupOptions: {
      input: {
        main: resolve(__dirname, "index.html"),
        debug: resolve(__dirname, "debug.html"),
        notify: resolve(__dirname, "notify.html"),
        tray: resolve(__dirname, "tray.html"),
      },
    },
  },
});
