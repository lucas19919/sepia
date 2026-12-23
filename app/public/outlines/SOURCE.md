# The world's outlines

`ne_110m_land.geojson` is Natural Earth's low-detail (1:110m) land: 127 polygons, 138,160 bytes, SHA-256
`9e0729ee253ca7d7a5c4ae9395fb1902264c5377c52e224d13dd85010e2835d9`.

- **From:** `geojson/ne_110m_land.geojson` in the `nvkelso/natural-earth-vector` repository on GitHub, downloaded on
  2026-11-30 from its `master` branch.
- **Licence:** public domain. Natural Earth's terms of use (naturalearthdata.com/about/terms-of-use) put all of its
  raster and vector data in the public domain, so no permission is needed and attribution isn't required.
- **Used by:** `app/src/components/WorldMap.tsx`, for the map under the canvas (I3) and the map chart. Sepia serves
  it itself, so nothing is fetched from anywhere else and the content security policy stays `'self'`.

It's data. Nothing here is run.
