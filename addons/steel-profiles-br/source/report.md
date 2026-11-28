# Steel profiles · BR: generator report

Written by scripts/build_steel_profiles.py. Every size is drawn with Built's parametric
families; area and mass (7850 kg/m³) are computed from the drawing and compared with the
listed values (limit 1 %, 2 % for sloped flanges).

79 sizes in the pack, 0 left out.

| Family file | Sizes | Largest area deviation | Largest mass deviation |
|---|---|---|---|
| w.csv | 74 | 0.16 % | 2.86 % |
| hp.csv | 5 | 0.06 % | 0.92 % |

## Kept with a nominal mass more than the limit away

These families list the designation's nominal mass, not a computed one; their area matches.

| Size | Family file | Computed mass | Nominal mass | Deviation |
|---|---|---|---|---|
| W 150 x 18.0 | w.csv | 18.36 | 18 | +2.02 % |
| W 150 x 22.5 | w.csv | 22.74 | 22.5 | +1.08 % |
| W 150 x 24.0 | w.csv | 24.69 | 24 | +2.86 % |
| W 150 x 29.8 | w.csv | 30.18 | 29.8 | +1.29 % |
| W 150 x 37.1 | w.csv | 37.55 | 37.1 | +1.20 % |
| W 200 x 15.0 | w.csv | 15.24 | 15 | +1.59 % |
| W 200 x 19.3 | w.csv | 19.73 | 19.3 | +2.25 % |
| W 200 x 22.5 | w.csv | 22.73 | 22.5 | +1.03 % |
| W 200 x 26.6 | w.csv | 26.87 | 26.6 | +1.03 % |
| W 200 x 31.3 | w.csv | 31.66 | 31.3 | +1.14 % |
| W 200 x 52.0 | w.csv | 52.54 | 52 | +1.03 % |
| W 200 x 59.0 | w.csv | 59.65 | 59 | +1.09 % |
| W 200 x 86.0 | w.csv | 87.02 | 86 | +1.18 % |
| W 250 x 17.9 | w.csv | 18.14 | 17.9 | +1.32 % |
| W 250 x 22.3 | w.csv | 22.66 | 22.3 | +1.61 % |
| W 250 x 25.3 | w.csv | 25.63 | 25.3 | +1.30 % |
| W 250 x 28.4 | w.csv | 28.75 | 28.4 | +1.22 % |
| W 250 x 38.5 | w.csv | 38.94 | 38.5 | +1.13 % |
| W 310 x 21.0 | w.csv | 21.39 | 21 | +1.84 % |
| W 310 x 23.8 | w.csv | 24.12 | 23.8 | +1.33 % |
| W 310 x 28.3 | w.csv | 28.64 | 28.3 | +1.21 % |
| W 310 x 32.7 | w.csv | 33.07 | 32.7 | +1.12 % |
| W 310 x 52.0 | w.csv | 52.62 | 52 | +1.19 % |
| W 360 x 39.0 | w.csv | 39.39 | 39 | +1.01 % |
| W 360 x 44.6 | w.csv | 45.28 | 44.6 | +1.54 % |
| W 360 x 58.0 | w.csv | 56.92 | 58 | -1.86 % |
| W 410 x 38.8 | w.csv | 39.47 | 38.8 | +1.74 % |
| W 410 x 53.0 | w.csv | 53.7 | 53 | +1.33 % |
| W 410 x 67.0 | w.csv | 67.77 | 67 | +1.15 % |
| W 460 x 68.0 | w.csv | 68.79 | 68 | +1.17 % |
| W 530 x 101.0 | w.csv | 102.1 | 101 | +1.05 % |
| W 610 x 101.0 | w.csv | 102.3 | 101 | +1.29 % |

## Left out

None.

## Library items

One Library item per series, its sizes as types: 2 items, 79 types.

| Item | Group | Types | Default type |
|---|---|---|---|
| W | I and H | 74 | W 360 × 39.0 |
| HP | I and H | 5 | HP 250 × 85.0 |
