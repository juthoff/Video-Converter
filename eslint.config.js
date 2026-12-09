import js from "@eslint/js";
import { defineConfig, globalIgnores } from "eslint/config";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

export default defineConfig(
  globalIgnores(["dist/", "target/", "src-tauri/"]),
  js.configs.recommended,
  tseslint.configs.recommended,
  {
    // Node scripts. Node's own modules are imported by name; these are the globals they use.
    files: ["scripts/**/*.mjs"],
    languageOptions: {
      globals: { AbortSignal: "readonly", console: "readonly", fetch: "readonly", URL: "readonly" },
    },
  },
  {
    files: ["ui/**/*.{ts,tsx}"],
    plugins: { "react-hooks": reactHooks },
    rules: {
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "error",
    },
  },
);
