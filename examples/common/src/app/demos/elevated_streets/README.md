# Elevated streets

These small extracts are for illustration. Heights and pier locations are
approximate and unsuitable for navigation.

Road geometry ©
[OpenStreetMap contributors](https://www.openstreetmap.org/copyright), via
[OpenFreeMap](https://openfreemap.org/) and
[OpenMapTiles](https://openmaptiles.org/). The two GeoJSON files are available
under the
[Open Database License 1.0](https://opendatacommons.org/licenses/odbl/1-0/).

- Dallas uses the bridge levels at the High Five interchange to model ramps
  rising from a flat map. Each level is spaced eight metres apart.
- Seattle uses bridge deck returns from the
  [USGS 3DEP King County survey](https://s3-us-west-2.amazonaws.com/usgs-lidar-public/WA_KingCo_1_2021/ept.json)
  to estimate elevations along southbound I-5 and Lakeview Boulevard East. The
  exit ramp, obscured sections and transitions to the surrounding roads use
  interpolated or illustrative heights. Pier heights use
  [Mapterhorn terrain](https://mapterhorn.com/attribution).

Each feature groups roads on one level, ordered from bottom to top. Positions
are longitude, latitude and absolute height in metres. The collection's `piers`
list uses height above ground instead. `replaces` lists the OpenFreeMap
transportation feature IDs to hide while drawing the elevated roads. If the
tiles change, check for duplicate roads and update the IDs from the zoom 14
tiles (Dallas 3787–3788/6603, Seattle 2624/5720).
