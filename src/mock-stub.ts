/**
 * 生产构建里的 `src/mock.ts` 替身。
 *
 * `api.ts` 里的每条命令都带一个「浏览器预览模式」的兜底实现，代码直接引用
 * `mockApi`，所以静态引入会把 3000 行假数据一起打进安装包——桌面端永远走不到
 * 那条分支（`IS_TAURI` 恒为 true）。
 *
 * vite.config.ts 在 `build` 时把 `./mock` 指到这里，`npm run dev`（纯浏览器调界面）
 * 仍然用真的 mock。万一哪天真的在生产里调到了，直接抛错，不会静默返回假数据。
 */
export const mockApi = new Proxy(
  {},
  {
    get() {
      return () => {
        throw new Error("mock 数据只在浏览器预览模式下可用");
      };
    },
  },
) as Record<string, (...args: unknown[]) => Promise<never>>;
