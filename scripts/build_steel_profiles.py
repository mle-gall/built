"""Turn the provisional steel profile sources into Library profile items.

Each `addons/steel-profiles-<region>/source/` folder holds one CSV per
family (only the defining dimensions, as published) and `sources.json`
(where every value came from). This script draws every size with Built's
own parametric families, computes its area, mass (7850 kg/m³), second
moments and elastic moduli, checks them against the listed area and mass,
and writes one `rows/<uid>.builtpreset` per series as the standard names it
(HEA, IPE A, W, HSS rectangular…) with its sizes as a type table, and the
pack's manifest:

    .venv/bin/python scripts/build_steel_profiles.py            # every steel pack
    .venv/bin/python scripts/build_steel_profiles.py steel-profiles-en
    .venv/bin/python scripts/build_steel_profiles.py --check    # compare, write nothing

A size whose computed area or mass is off by more than 1 % (2 % for sloped
flanges) stays out of the pack and is listed in `source/report.md` with the
reason. Every type is `provisional` until it is checked against the
purchased standard; see addons/steel-profiles-PROVENANCE.md. The table
format is rust/built_types (`Table`, `TypeRef`); addons/README.md has the
rules.
"""
import argparse
import csv
import hashlib
import json
import math
import re
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.build_addons import ADDONS, rehash  # noqa: E402

DENSITY = 7850.0  # kg/m³
TOLERANCE = 0.01
TOLERANCE_SLOPED = 0.02
SEGMENTS = 512
NUMBERS = ["h", "b", "tw", "tf", "r1", "r2", "slope", "mass", "area"]


def _sizes(path):
    with open(path, newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            size = {"designation": row["designation"].strip(), "status": row["status"], "source": row["source"]}
            for k in NUMBERS:
                size[k] = float(row[k]) if row[k] not in ("", None) else None
            yield size


def params(shape, s, family):
    """A size's dimensions as the parametric family's params (mm)."""
    p = {}
    if shape in ("i", "channel", "tee"):
        p = {"height": s["h"], "width": s["b"], "web": s["tw"], "flange": s["tf"], "radius": s["r1"] or 0}
        if s["r2"]:
            p["toe"] = s["r2"]
        if s["slope"]:
            p["slope"] = s["slope"]
            # Where the tabulated flange thickness is measured, from the tip.
            at = family.get("flange_at")
            if at == "b/4":
                p["flange_at"] = s["b"] / 4
            elif at == "b/2":
                p["flange_at"] = s["b"] / 2
            elif at == "(b-tw)/2":
                p["flange_at"] = (s["b"] - s["tw"]) / 2
    elif shape == "angle":
        p = {"height": s["h"], "width": s["b"], "web": s["tw"], "radius": s["r1"] or 0}
        if s["r2"]:
            p["toe"] = s["r2"]
    elif shape == "rhs":
        p = {"height": s["h"], "width": s["b"], "web": s["tw"], "radius": s["r1"] or 0}
        if s["r2"]:
            p["inner"] = s["r2"]
    elif shape == "chs":
        p = {"height": s["h"], "width": s["h"], "web": s["tw"]}
    else:
        raise ValueError(f"unknown shape {shape}")
    return {k: round(v, 4) for k, v in p.items()}


def slug(designation):
    """`IPE 200` → `ipe200`, `HSS3-1/2X3-1/2X3/16` → `hss3-1_2x3-1_2x3_16`."""
    text = designation.lower().replace("×", "x").replace("/", "_")
    return "".join(c for c in text if c.isalnum() or c in ".x-_")


def source_ids(cited):
    """`ob-ub;r1=bb-ub`: the row's source, then sources of single columns."""
    first, *rest = cited.split(";")
    return [first] + [part.split("=", 1)[1] for part in rest]


def design_params(shape, p, s):
    """The wall a tube's listed area was computed with (AISC: the design
    thickness, 0.93 × nominal for ERW), radii scaled with it."""
    if shape not in ("rhs", "chs") or not s["tf"] or s["tf"] == s["tw"]:
        return p
    k = s["tf"] / s["tw"]
    q = dict(p, web=s["tf"])
    for r in ("radius", "inner"):
        if r in q:
            q[r] = round(q[r] * k, 4)
    return q


def aliases(designation, family, text):
    """Other names a size is searched by: HE 200 A is also HEA 200, ISMB 300
    is MB 300, W8 × 18 is W8X18 as AISC writes it."""
    out = []
    m = re.fullmatch(r"HE (\d+) (AA|A|B|C|M)", designation)
    if m:
        out.append(f"HE{m.group(2)} {m.group(1)}")
    if designation.startswith("IS") and " " in designation:
        out.append(designation[2:])
    if family.get("label_x") and designation != text:
        out.append(designation)
    return out


def label(designation, family):
    text = designation.replace(" x ", " × ")
    if family.get("label_x"):
        # W8X18 → W8 × 18; Pipe8XXS keeps its schedule letters.
        text = re.sub(r"(?<=[\d/])X(?=[\d.])", " × ", text)
    return f"{text} ({family['label_suffix']})" if family.get("label_suffix") else text


def section(props, listed_area, listed_mass):
    area = props["area"]
    return {
        "area_cm2": round(area / 100, 3),
        "mass_kg_m": round(area * 1e-6 * DENSITY, 3),
        "iy_cm4": round(props["i_xx"] / 1e4, 2),
        "iz_cm4": round(props["i_yy"] / 1e4, 2),
        "iu_cm4": round(props["i_u"] / 1e4, 2),
        "iv_cm4": round(props["i_v"] / 1e4, 2),
        "wy_cm3": round(props["w_xx"] / 1e3, 2),
        "wz_cm3": round(props["w_yy"] / 1e3, 2),
        "centroid_mm": [round(props["cx"], 2), round(props["cy"], 2)],
        "density": DENSITY,
        "listed": {"area_cm2": listed_area, "mass_kg_m": listed_mass},
    }


def evaluate(folder):
    """Every size of a pack folder: its row content, or why it stays out."""
    from built_core import command_protocol

    src = json.loads((folder / "source/sources.json").read_text(encoding="utf-8"))
    sources = src["sources"]
    kept, refused, stats, nominal_off = [], [], {}, []
    for family in src["families"]:
        shape = family["shape"]
        tol = TOLERANCE_SLOPED if family.get("sloped") else TOLERANCE
        worst = [0.0, 0.0]
        sizes = list(_sizes(folder / "source" / family["file"]))
        for s in sizes:
            for sid in source_ids(s["source"]):
                if sid not in sources:
                    raise ValueError(f"{family['file']}: {s['designation']} cites unknown source {sid}")
            key = src.get("keys", {}).get(f"{family['file']}:{s['designation']}") or \
                f"{src['prefix']}/{slug(s['designation'])}{family.get('key_suffix', '')}"
            p = params(shape, s, family)
            why = None
            try:
                props = command_protocol.profile_properties({"family": shape, "params": p}, SEGMENTS)
            except ValueError as e:
                props, why = None, f"the {shape} family cannot draw it ({e})"
            if props:
                design = design_params(shape, p, s)
                checked = props if design == p else command_protocol.profile_properties({"family": shape, "params": design}, SEGMENTS)
                area_cm2 = checked["area"] / 100
                mass = props["area"] * 1e-6 * DENSITY
                da = area_cm2 / s["area"] - 1 if s["area"] else None
                dm = mass / s["mass"] - 1 if s["mass"] else None
                if da is None and dm is None:
                    why = "no listed area or mass to check against"
                nominal = family.get("mass") == "nominal"
                for name, d, listed, ours in (("area", da, s["area"], area_cm2), ("mass", dm, s["mass"], mass)):
                    if d is not None:
                        worst[0 if name == "area" else 1] = max(worst[0 if name == "area" else 1], abs(d))
                        if abs(d) > tol and name == "mass" and nominal and da is not None:
                            # A designation's nominal mass (W 150 x 18) is not a computed value:
                            # the area decides, the deviation is reported.
                            nominal_off.append((s["designation"], family["file"], ours, listed, d))
                        elif abs(d) > tol and not why:
                            why = f"computed {name} {ours:.4g} vs listed {listed:g} ({d * 100:+.2f} %, limit {tol * 100:g} %)"
            entry = {"family": family, "size": s, "key": key, "params": p, "props": props,
                     "label": label(s["designation"], family)}
            note = src.get("notes", {}).get(f"{family['file']}:{s['designation']}") or family.get("left_out_note")
            if why and note:
                why = f"{why}. {note}"
            (refused if why else kept).append({**entry, "why": why})
        stats[family["file"]] = {"sizes": len(sizes), "worst_area": worst[0], "worst_mass": worst[1]}
    stats["_nominal"] = nominal_off
    return src, kept, refused, stats


def _canonical(row):
    return {k: v for k, v in row.items() if k not in ("rev", "hash")}


# ---------------------------------------------------------------- series items

GROUPS = {"i": "I and H", "channel": "Channels", "angle": "Angles", "tee": "Tees", "rhs": "Hollow", "chs": "Hollow"}
# AISC shapes named depth × weight ("W12 × 26"): two pick keys.
DEPTH_WEIGHT = {"W", "HP", "M", "S", "WT", "MT", "ST"}
# The order items of one family file are listed in.
SPLIT_ORDER = ["HEA", "HEAA", "HEB", "HEM", "HEC", "HE heavy", "IPE", "IPE A", "IPE AA", "IPE O", "IPE V"]
# Pairs to confirm against the purchased ASME B36.10M / ISO 6708 tables.
DN_UNSURE = {"3-1/2": "DN 90 is in ISO 6708 but rarely stocked; confirm",
             "5": "EN 10255 DN 125 is 139.7 mm, this pipe 141.3 mm: confirm the alias is wanted",
             "6": "EN 10255 DN 150 is 165.1 mm, this pipe 168.3 mm: confirm the alias is wanted"}
# ASME B36.10M nominal pipe size → ISO 6708 DN.
DN = {"1/8": 6, "1/4": 8, "3/8": 10, "1/2": 15, "3/4": 20, "1": 25, "1-1/4": 32, "1-1/2": 40, "2": 50,
      "2-1/2": 65, "3": 80, "3-1/2": 90, "4": 100, "5": 125, "6": 150, "8": 200, "10": 250, "12": 300,
      "14": 350, "16": 400, "18": 450, "20": 500, "24": 600, "26": 650}


def _nps(text):
    whole, _, frac = text.partition("-")
    if "/" in whole:
        frac, whole = whole, "0"
    a, _, b = frac.partition("/")
    return int(whole) + (int(a) / int(b) if frac else 0)


def pipe_schedule(nps, schedule):
    """The ASME schedule number a weight class equals for this size: STD is
    Sch 40 up to NPS 10, XS is Sch 80 up to NPS 8 (ASME B36.10M)."""
    n = _nps(nps)
    if schedule == "STD" and n <= 10:
        return 40
    if schedule == "XS" and n <= 8:
        return 80
    return None


def _x(text):
    return text.replace(" x ", " × ")


def split(src, family, designation):
    """A size's item (the series as the standard names it), its pick values
    and the item's type-name template ('' = "{item} {size}")."""
    series, prefix = family["series"], src["prefix"]
    d = designation
    if family["file"] == "he.csv" and prefix == "en":
        m = re.fullmatch(r"HE (\d+) (AA|A|B|C|M)", d)
        if m:
            return f"HE{m.group(2)}", {"size": m.group(1)}, ""
        m = re.fullmatch(r"HE (\d+ x \S+)", d)
        return "HE heavy", {"size": _x(m.group(1))}, "HE {size}"
    if family["file"] == "ipe.csv" and prefix == "en":
        m = re.fullmatch(r"IPE (?:(AA|A|O|V) )?(.+)", d)
        return " ".join(filter(None, ["IPE", m.group(1)])), {"size": _x(m.group(2))}, ""
    if prefix == "aisc" and series in DEPTH_WEIGHT:
        m = re.fullmatch(r"([A-Z]+[\d.]+)X([\d.]+)", d)
        return series, {"depth": m.group(1), "weight": _num(float(m.group(2)))}, "{depth} × {weight}"
    if prefix == "aisc" and series == "Pipe":
        m = re.fullmatch(r"Pipe([\d/-]+?)(STD|XXS|XS)", d)
        return series, {"nps": m.group(1), "schedule": m.group(2)}, "Pipe {nps} · {schedule}"
    m = re.fullmatch(r"(\d+) (UB|UC|UBP) ([\d.]+)", d)
    if m and prefix == "as-nzs":
        return series, {"depth": m.group(1), "mass_kg": m.group(3)}, "{depth} %s {mass_kg}" % m.group(2)
    m = re.fullmatch(r"(.+) (EA|UA|PFC|TFB)", d)
    if m and prefix == "as-nzs":
        return series, {"size": _x(m.group(1))}, "{size} %s" % m.group(2)
    if family["file"] == "hl.csv":
        # HL and HLZ in one series: the designation is the key.
        return series, {"size": _x(d)}, "{size}"
    m = re.fullmatch(r"([A-Za-z]+)\((\w+)\) (\d.*)", d)
    if m:
        # ISLB(P) 100, the parallel-flange variant listed with ISLB: "ISLB 100 (P)".
        d = f"{m.group(1)} {m.group(3)} ({m.group(2)})"
    m = re.fullmatch(r"([A-Za-z]+ ?)(\d.*)", d)
    stem, rest = m.group(1), m.group(2)
    size = re.sub(r"(?<=[\d/])X(?=[\d.])", " × ", rest) if family.get("label_x") else _x(rest)
    name = "" if stem == series + " " else stem + "{size}"
    if family.get("label_suffix"):
        name = f"{stem}{{size}} ({family['label_suffix']})"
    return series, {"size": size}, name


def _num(v):
    """Whole numbers without a decimal point, as the table shows them."""
    if isinstance(v, float) and v.is_integer():
        return int(v)
    return v


def _natural(text):
    out, digits, letters = [], "", ""

    def flush():
        nonlocal digits
        if digits:
            whole, _, frac = digits.partition(".")
            out.append((0, int(whole), int((frac + "000000")[:6])))
            digits = ""
    for c in text:
        if c in "0123456789" or (c == "." and digits and "." not in digits):
            if letters:
                out.append((1, letters.lower()))
                letters = ""
            digits += c
        else:
            flush()
            if not c.isspace():
                letters += c
    flush()
    if letters:
        out.append((1, letters.lower()))
    return out


def natural_key(text):
    """Table::sorted's order (built_types natural_cmp): 80 before 100."""
    return (_natural(text), text)


def _show(v):
    if isinstance(v, bool):
        return str(v).lower()
    if isinstance(v, (int, float)):
        if float(v).is_integer():
            return str(int(v))
        return f"{v:.3f}".rstrip("0").rstrip(".")
    return "" if v is None else str(v)


def picks(table):
    cols = sorted((c for c in table["columns"] if c.get("pick")), key=lambda c: c["pick"])
    return cols or table["columns"][:1]


def key_label(table, row):
    """The key as shown: the pick values joined with × (Table::key_label)."""
    return " × ".join(s for s in (_show(row["values"].get(c["key"])) for c in picks(table)) if s)


def type_name(table, item, row):
    """The type's full name (Table::type_name): "HEA 200", "W12 × 26"."""
    if not table.get("name"):
        key = key_label(table, row)
        return f"{item} {key}" if item else key
    out = table["name"].replace("{item}", item)
    for c in table["columns"]:
        out = out.replace("{" + c["key"] + "}", _show(row["values"].get(c["key"])))
    return out


def driven(table, row):
    """The parameters a type sets (Table::params)."""
    return {c["drives"]: float(row["values"][c["key"]]) for c in table["columns"]
            if c.get("drives") and isinstance(row["values"].get(c["key"]), (int, float))}


def type_ref(item, row):
    """A placed object's TypeRef (built_types serde form) for `row` of `item`."""
    table = item["types"]
    return {"item": item["uid"], "id": row["id"], "name": type_name(table, item["name"], row),
            "item_name": item["name"], "label": key_label(table, row),
            "values": dict(sorted(row["values"].items())),
            "drives": dict(sorted((c["key"], c["drives"]) for c in table["columns"] if c.get("drives")))}


def profile_of(item, row):
    """`values.profile` of a member drawn with type `row` of `item`."""
    ref = type_ref(item, row)
    return {"library": row["id"], "family": item["values"]["profile"]["family"],
            "params": driven(item["types"], row), "catalogue": {"name": ref["name"]}, "type": ref}


def _length(key, drives, **more):
    return {"key": key, "kind": "length", "unit": "mm", "drives": drives, **more}


def columns(shape, pick_cols, used):
    """The table's columns for a shape family: the pick keys, the driven
    dimensions (as `params()` names them), the computed section values."""
    cols = list(pick_cols)
    if shape in ("i", "channel", "tee"):
        cols += [_length("h", "height"), _length("b", "width"), _length("tw", "web"), _length("tf", "flange"),
                 _length("r", "radius")]
        if "toe" in used:
            cols.append(_length("r2", "toe", more=True))
        if "slope" in used:
            cols.append({"key": "slope", "kind": "number", "unit": "%", "drives": "slope", "more": True})
        if "flange_at" in used:
            cols.append(_length("flange_at", "flange_at", more=True))
    elif shape == "angle":
        cols += [_length("h", "height"), _length("b", "width"), _length("t", "web"), _length("r", "radius")]
        if "toe" in used:
            cols.append(_length("r2", "toe", more=True))
    elif shape == "rhs":
        cols += [_length("h", "height"), _length("b", "width"), _length("t", "web"), _length("r", "radius")]
        if "inner" in used:
            cols.append(_length("r2", "inner", label="r inner", more=True))
    elif shape == "chs":
        # The round family draws width = height: D drives both, the second
        # through a copy kept with the other columns.
        cols += [_length("D", "height"), _length("t", "web"), _length("Dw", "width", label="D (width)", more=True)]
    cols += [{"key": "A", "kind": "number", "unit": "cm²", "computed": True},
             {"key": "mass", "label": "kg/m", "kind": "number", "unit": "kg/m", "computed": True},
             {"key": "Iy", "kind": "number", "unit": "cm⁴", "computed": True, "more": True},
             {"key": "Iz", "kind": "number", "unit": "cm⁴", "computed": True, "more": True}]
    if shape == "angle":
        cols += [{"key": "Iu", "kind": "number", "unit": "cm⁴", "computed": True, "more": True},
                 {"key": "Iv", "kind": "number", "unit": "cm⁴", "computed": True, "more": True}]
    cols += [{"key": "Wy", "kind": "number", "unit": "cm³", "computed": True, "more": True},
             {"key": "Wz", "kind": "number", "unit": "cm³", "computed": True, "more": True}]
    return cols


PICK_COLUMNS = {
    "size": [{"key": "size", "label": "Size", "kind": "text", "pick": 1}],
    "depth": [{"key": "depth", "label": "Depth", "kind": "text", "pick": 1},
              {"key": "weight", "label": "Weight", "kind": "number", "unit": "lb/ft", "pick": 2}],
    # AS/NZS 610 UB 125, 150 UB 14.0: the mass as the designation writes it.
    "depth_mass": [{"key": "depth", "label": "Depth", "kind": "text", "pick": 1},
                   {"key": "mass_kg", "label": "Mass", "kind": "text", "unit": "kg/m", "pick": 2}],
    "nps": [{"key": "nps", "label": "NPS", "kind": "text", "pick": 1},
            {"key": "schedule", "label": "Sch", "kind": "choice", "pick": 2, "choices": ["STD", "XS", "XXS"]}],
}
TABLE_LABEL = {"size": "Size", "depth": "Depth × Weight", "depth_mass": "Depth × Mass", "nps": "NPS × Sch"}


def type_values(shape, pick_values, p, sec):
    v = dict(pick_values)
    names = {"height": "h", "width": "b", "web": "tw" if shape in ("i", "channel", "tee") else "t",
             "flange": "tf", "radius": "r", "toe": "r2", "inner": "r2", "slope": "slope", "flange_at": "flange_at"}
    if shape == "chs":
        names = {"height": "D", "width": "Dw", "web": "t"}
    for param, value in p.items():
        v[names[param]] = _num(value)
    v.update({"A": _num(sec["area_cm2"]), "mass": _num(sec["mass_kg_m"]),
              "Iy": _num(sec["iy_cm4"]), "Iz": _num(sec["iz_cm4"])})
    if shape == "angle":
        v.update({"Iu": _num(sec["iu_cm4"]), "Iv": _num(sec["iv_cm4"])})
    v.update({"Wy": _num(sec["wy_cm3"]), "Wz": _num(sec["wz_cm3"])})
    return v


def type_aliases(item_name, name, e, picked):
    """Other names a type is searched by: the old designation (HE 200 A),
    spellings without spaces (HEA200), German IPBl/IPB/IPBv, ISMB 300 as
    MB 300, W8X18 as AISC writes it, DN for a pipe."""
    s, fam = e["size"], e["family"]
    out = [e["label"], *aliases(s["designation"], fam, e["label"]), s["designation"]]
    for n in (name, e["label"]):
        if "×" not in n and "(" not in n and " " in n:
            out.append(n.replace(" ", ""))
    german = {"HEA": "IPBl", "HEB": "IPB", "HEM": "IPBv"}.get(item_name)
    if german:
        out.append(f"{german} {picked['size']}")
    if item_name == "Pipe" and fam["file"] == "pipe.csv":
        sch = pipe_schedule(picked["nps"], picked["schedule"])
        if sch and picked["nps"] in DN:
            out.append(f"DN{DN[picked['nps']]} Sch {sch}")
    seen, result = {name}, []
    for a in out:
        if a and a not in seen:
            seen.add(a)
            result.append(a)
    return result


def item_uid(prefix, name):
    slug_ = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    return hashlib.sha256(f"built/steel-profiles/item/{prefix}/{slug_}".encode()).hexdigest()[:16]


def items_for(src, kept, pack_name):
    """One row per series item: its type table, the default (middle) type in
    `values.profile`. Item and table order follow the family files."""
    groups = {}
    for e in kept:
        item, picked, name = split(src, e["family"], e["size"]["designation"])
        g = groups.setdefault((e["family"]["file"], item), {"family": e["family"], "name": name, "entries": []})
        if g["name"] != name:
            raise ValueError(f"{item}: sizes disagree on the type name ({g['name']!r} vs {name!r})")
        g["entries"].append((e, picked))
    order = {f["file"]: i for i, f in enumerate(src["families"])}
    keys = sorted(groups, key=lambda k: (order[k[0]], SPLIT_ORDER.index(k[1]) if k[1] in SPLIT_ORDER else -1))
    items = []
    for fam_file, item_name in keys:
        g = groups[(fam_file, item_name)]
        fam, shape = g["family"], g["family"]["shape"]
        first = g["entries"][0][1]
        kind = "depth_mass" if "mass_kg" in first else next(iter(first))
        used = {k for e, _ in g["entries"] for k in e["params"]}
        table = {"v": 1, "label": TABLE_LABEL[kind], **({"name": g["name"]} if g["name"] else {}),
                 "columns": columns(shape, PICK_COLUMNS[kind], used), "rows": []}
        sources = {}
        for e, picked in g["entries"]:
            sec = section(e["props"], e["size"]["area"], e["size"]["mass"])
            row = {"id": e["key"], "values": type_values(shape, picked, e["params"], sec)}
            name = type_name(table, item_name, row)
            if names := type_aliases(item_name, name, e, picked):
                row["aliases"] = names
            row["source"] = e["size"]["source"]
            row["provisional"] = e["size"]["status"] == "provisional"
            table["rows"].append(row)
            for sid in source_ids(e["size"]["source"]):
                sources.setdefault(sid, src["sources"][sid]["url"])
        table["rows"].sort(key=lambda r: natural_key(key_label(table, r)))
        ids = [r["id"] for r in table["rows"]]
        if len(ids) != len(set(ids)):
            raise ValueError(f"{item_name}: duplicate type ids")
        statuses = {e["size"]["status"] for e, _ in g["entries"]}
        item = {"uid": item_uid(src["prefix"], item_name), "name": item_name, "rev": 1, "pack": pack_name,
                "primitive": "sweep", "profile_item": True,
                "record": {"class": fam.get("ifc_class", "IfcBeam")}, "locks": {}, "values": {}, "types": table,
                "provenance": {"created_with": "Built", "status": "provisional" if "provisional" in statuses else statuses.pop(),
                               "standard": fam["standard"], "series": item_name,
                               "group": "Pipe" if fam["series"] == "Pipe" else GROUPS[shape], "sources": sources},
                "depends": []}
        default = table["rows"][len(table["rows"]) // 2]
        ref = type_ref(item, default)
        item["values"] = {"profile": {"library": default["id"], "family": shape, "params": driven(table, default),
                                      "catalogue": {"name": ref["name"]}, "type": ref}}
        items.append(item)
    return items


def rows_for(folder, src, kept):
    """The row files' content: one item per series, and the pack's other rows
    (member presets) with a TypeRef to the size they use. A row whose content
    changed raises its rev."""
    from built_core import command_protocol

    existing = {}
    for path in (folder / "rows").glob("*.builtpreset"):
        row = json.loads(path.read_text(encoding="utf-8"))
        existing[row["uid"]] = row
    pack_name = json.loads((folder / "pack.json").read_text(encoding="utf-8"))["pack"]["name"]
    items = items_for(src, kept, pack_name)
    index = {r["id"]: (item, r) for item in items for r in item["types"]["rows"]}
    keep = []
    for old in existing.values():
        if old.get("profile_size") or old.get("profile_item"):
            continue
        row = json.loads(json.dumps(old))
        profile = row.get("values", {}).get("profile")
        if isinstance(profile, dict) and profile.get("library") in index:
            item, type_row = index[profile["library"]]
            profile["type"] = type_ref(item, type_row)
            # A member preset draws its size as listed (else it reads as Custom).
            listed = driven(item["types"], type_row)
            if any(abs(listed.get(k, v) - v) > 1e-9 for k, v in profile.get("params", {}).items()) or set(listed) - set(profile.get("params", {})):
                profile["params"] = listed
        keep.append(row)
    for row in items + keep:
        old = existing.get(row["uid"])
        row["rev"] = (old.get("rev", 1) + (0 if _canonical(old) == _canonical(row) else 1)) if old else row.get("rev", 1)
        row["hash"] = command_protocol.pack_row_hash(row)
    return keep, items


def report(folder, src, kept, refused, stats, items=()):
    lines = [f"# {src['title']}: generator report", "",
             "Written by scripts/build_steel_profiles.py. Every size is drawn with Built's parametric",
             "families; area and mass (7850 kg/m³) are computed from the drawing and compared with the",
             f"listed values (limit {TOLERANCE * 100:g} %, {TOLERANCE_SLOPED * 100:g} % for sloped flanges).", "",
             f"{len(kept)} sizes in the pack, {len(refused)} left out.", "",
             "| Family file | Sizes | Largest area deviation | Largest mass deviation |", "|---|---|---|---|"]
    for name, st in stats.items():
        if name == "_nominal":
            continue
        lines.append(f"| {name} | {st['sizes']} | {st['worst_area'] * 100:.2f} % | {st['worst_mass'] * 100:.2f} % |")
    if stats.get("_nominal"):
        lines += ["", "## Kept with a nominal mass more than the limit away", "",
                  "These families list the designation's nominal mass, not a computed one; their area matches.", "",
                  "| Size | Family file | Computed mass | Nominal mass | Deviation |", "|---|---|---|---|---|"]
        lines += [f"| {d} | {f} | {o:.4g} | {m:g} | {x * 100:+.2f} % |" for d, f, o, m, x in stats["_nominal"]]
    lines += ["", "## Left out", ""]
    if refused:
        lines += ["| Size | Family file | Why |", "|---|---|---|"]
        lines += [f"| {e['size']['designation']} | {e['family']['file']} | {e['why']} |" for e in refused]
    else:
        lines.append("None.")
    if items:
        lines += ["", "## Library items", "",
                  f"One Library item per series, its sizes as types: {len(items)} items, "
                  f"{sum(len(i['types']['rows']) for i in items)} types.", "",
                  "| Item | Group | Types | Default type |", "|---|---|---|---|"]
        lines += [f"| {i['name']} | {i['provenance']['group']} | {len(i['types']['rows'])} | "
                  f"{i['values']['profile']['catalogue']['name']} |" for i in items]
    dn = [(r["values"]["nps"], r["values"]["schedule"], a) for i in items for r in i["types"]["rows"]
          for a in r.get("aliases", ()) if a.startswith("DN")]
    if dn:
        lines += ["", "## DN aliases", "",
                  "A pipe is also found by its ISO 6708 DN and the schedule its weight class equals",
                  "(ASME B36.10M: STD = Sch 40 up to NPS 10, XS = Sch 80 up to NPS 8). Larger STD and XS sizes",
                  "and every XXS size have no schedule-number equivalent and get no DN alias.", "",
                  "| NPS | Weight class | Alias | Check |", "|---|---|---|---|"]
        lines += [f"| {n} | {s} | {a} | {DN_UNSURE.get(n, '')} |" for n, s, a in dn]
    return "\n".join(lines) + "\n"


def generate(folder, check=False):
    src, kept, refused, stats = evaluate(folder)
    keep, items = rows_for(folder, src, kept)
    text = report(folder, src, kept, refused, stats, items)
    wanted = {f"rows/{r['uid']}.builtpreset": json.dumps(r, indent=2, ensure_ascii=False) + "\n" for r in keep + items}
    stale = [p for p in (folder / "rows").glob("*.builtpreset") if f"rows/{p.name}" not in wanted]
    differs = [n for n, t in wanted.items() if not (folder / n).is_file() or (folder / n).read_text(encoding="utf-8") != t]
    if (folder / "source/report.md").read_text(encoding="utf-8") != text if (folder / "source/report.md").is_file() else True:
        differs.append("source/report.md")
    manifest_path = folder / "pack.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    kept_names = [f"rows/{r['uid']}.builtpreset" for r in keep]
    rows = [n for n in manifest["rows"] if n in kept_names] + [n for n in kept_names if n not in manifest["rows"]] + \
        [f"rows/{r['uid']}.builtpreset" for r in items]
    if rows != manifest["rows"]:
        differs.append("pack.json")
    if check:
        return differs + [str(p.relative_to(folder)) for p in stale], kept, refused
    for p in stale:
        p.unlink()
    for name, t in wanted.items():
        if (folder / name).is_file() and (folder / name).read_text(encoding="utf-8") == t:
            continue
        (folder / name).write_text(t, encoding="utf-8")
    (folder / "source/report.md").write_text(text, encoding="utf-8")
    manifest["rows"] = rows
    manifest["pack"]["files"] = {n: h for n, h in manifest["pack"].get("files", {}).items() if n in rows}
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    rehash(folder)
    return differs, kept, refused


PROVENANCE = ADDONS / "steel-profiles-PROVENANCE.md"


def provenance(summaries):
    """addons/steel-profiles-PROVENANCE.md: per pack, families, counts, sources, what replaces them."""
    out = ["# Steel profile packs: provenance", "",
           "Generated by scripts/build_steel_profiles.py from each pack's `source/sources.json` and",
           "`source/report.md`. **Every size in these packs is provisional**: its dimensions were",
           "transcribed from the public sources below (free previews of the standards, standards or",
           "industry bodies, mill catalogues), cross-checked where a second source exists",
           "(`source/crosscheck.md`), and drawn with Built's own parametric families, which compute",
           "every property. They stay provisional until each size is checked against the purchased",
           "standard named in the last column; replace a size by editing its family CSV and running the",
           "generator. No proprietary software catalogue was used. Pack content is CC0-1.0.", ""]
    for folder, src, kept, refused in summaries:
        counts = {}
        for e in kept:
            counts[e["family"]["file"]] = counts.get(e["family"]["file"], 0) + 1
        out += [f"## {src['title']} (`addons/{folder.name}`)", "", src.get("note", ""), "",
                f"{len(kept)} sizes; {len(refused)} left out (listed with the reason in `source/report.md`).", "",
                "| Family | Shape | Standard | Sizes | Sources | Provisional values | Replaced by |", "|---|---|---|---|---|---|---|"]
        for fam in src["families"]:
            ids = set()
            for e in kept:
                if e["family"]["file"] == fam["file"]:
                    ids.update(source_ids(e["size"]["source"]))
            flags = []
            if fam.get("sloped"):
                flags.append(f"flange slope and where tf is measured ({fam.get('flange_at', 'outstand middle')})")
            if fam["shape"] in ("i", "channel", "tee", "angle"):
                flags.append("root and toe radii")
            if fam["shape"] == "rhs":
                flags.append("corner radii")
            flags.append("all dimensions until checked")
            out.append(f"| {fam['series']} (`{fam['file']}`) | {fam['shape']} | {fam['standard']} | {counts.get(fam['file'], 0)} | "
                       f"{', '.join(sorted(ids)) or '-'} | {'; '.join(flags)} | {fam.get('replaced_by', '')} |")
        out += ["", "| Source | Title | Edition | Accessed | Columns used | Notes |", "|---|---|---|---|---|---|"]
        for sid, so in src["sources"].items():
            out.append(f"| `{sid}` | [{so['title']}]({so['url']}) | {so.get('edition', '')} | {so['accessed']} | {so.get('columns', '')} | {so.get('terms', '')} {so.get('kind', '')} |")
        if src.get("checks"):
            out += ["", "Cross-check sources: " + "; ".join(f"`{k}` {v.get('title', '')}" for k, v in src["checks"].items()) + "."]
        if src.get("missing"):
            out += ["", "Not covered yet: " + "; ".join(src["missing"]) + "."]
        out.append("")
    out += ["## Not built yet", "",
            "| Region | Families wanted | Why not yet | Where to start |", "|---|---|---|---|",
            "| Japan and Korea (JIS G 3192 / G 3466 / G 3444, KS D 3502) | H, I, channels, angles, square, rectangular and round tubes | "
            "the JSA preview of JIS G 3192:2024 stops before the tables; the mill catalogue found (Nippon Steel K004en) lists only "
            "the large export H sizes | the purchased JIS G 3192, or a domestic mill catalogue with r1/r2 (JFE, Tokyo Steel, Hyundai Steel) |",
            "| China (GB/T 11263, GB/T 706, GB/T 6728) | HW/HM/HN, I, channels, angles, hollow sections | no free table with radii found | "
            "the purchased standards, or a mill catalogue (Masteel, Laiwu) |", ""]
    return "\n".join(out)


def folders(names=()):
    found = sorted(p.parent.parent for p in ADDONS.glob("steel-profiles-*/source/sources.json"))
    return [f for f in found if not names or f.name in names]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("packs", nargs="*")
    parser.add_argument("--check", action="store_true", help="report what would change and exit non-zero")
    args = parser.parse_args()
    stale = False
    summaries = []
    for folder in folders(args.packs):
        differs, kept, refused = generate(folder, check=args.check)
        print(f"{folder.name}: {len(kept)} sizes, {len(refused)} left out" + (f", {len(differs)} files differ" if args.check else ""))
        stale |= bool(differs)
        summaries.append((folder, json.loads((folder / "source/sources.json").read_text(encoding="utf-8")), kept, refused))
    if not args.packs:
        text = provenance(summaries)
        if not PROVENANCE.is_file() or PROVENANCE.read_text(encoding="utf-8") != text:
            stale = True
            if not args.check:
                PROVENANCE.write_text(text, encoding="utf-8")
    sys.exit(1 if args.check and stale else 0)
