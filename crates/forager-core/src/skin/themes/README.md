The built-in skins of a hive, cut down to the values Forager reads.

- Source: `GET /api/theme.css?theme=<name>` of a hive running hivecommons/hive
  v6, read on 2026-12-30. The hive makes it from
  `src/pkg/dashboard/theme/themes/<name>.yaml` (Apache-2.0).
- Kept: the first `:root` and `body.light-mode` block, and in them only the
  names in `VALUES` in `../mod.rs`.
- `hive-dark` is what a hive sends when nobody chose a skin for it. It is only
  compared with: Forager then keeps its own look.
- Left out: the skins that only a hive's contributor profile uses.
