# Vendored packages

`maplibre-gl-6.23.0-pr9284-e3c55b6f.tgz` is MapLibre GL JS built from
[maplibre/maplibre-gl-js#9284](https://github.com/maplibre/maplibre-gl-js/pull/9284)
at `e3c55b6f`, which draws `heatmap-geometry-mode`. The page's GL JS comparison
uses it so that the line and area heatmaps showcase compares both renderers'
heatmaps. It holds the production bundle, worker, stylesheet and types
(`npm run build-css && npm run build-prod && npm run generate-typings`), without
source maps. Go back to a published `maplibre-gl` once a release draws the
property.
