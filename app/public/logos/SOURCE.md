# The systems' logos

Each `.svg` here is a system's own logo, as Build's Connect, Settings and Studio show it on its tile.

- **From:** two CC0 sets, SVG Logos (`@iconify-json/logos`) and simple-icons. Neither has Microsoft's products, which
  share Microsoft's mark here, or NetSuite, which is left out.
- **Licence:** CC0, so no permission is needed and attribution isn't required. Each logo stays its maker's trademark,
  shown only to name the system it belongs to.
- **Used by:** `app/src/pages/Connect.tsx`, Settings' setups (`app/src/components/Setups.tsx`) and Studio's models (`app/src/components/Providers.tsx`), which add Anthropic, Azure, Gemini, Google, Mistral, Ollama and OpenAI. Sepia serves them itself, so nothing is fetched from anywhere else and the
  content security policy stays `'self'`.

They're pictures. Nothing here is run.
