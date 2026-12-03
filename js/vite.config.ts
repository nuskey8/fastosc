import { defineConfig } from "vite-plus";

export default defineConfig({
  pack: {
    entry: ["src/index.ts"],
    platform: "neutral",
    format: "esm",
    dts: true,
    copy: ["generated/fastosc_bg.wasm", "../README.md", "../LICENSE-MIT", "../LICENSE-APACHE"],
  },
});
