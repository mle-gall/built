// SPDX-License-Identifier: GPL-3.0-or-later
//! What a schedule column shows: the field grammar (docs/documentation.md
//! §4.1). Fields name parameters by key and record data by path, never a
//! pack or a trade, so a door pack and a steel pack ship their schedules
//! as data.
//!
//! ```text
//! copy.name            the element's name
//! type.name            its type's name (a template's type row, a record type)
//! template.name        the template it was placed from
//! param.<key>          a template parameter
//! role.<key>.<field>   what a role took (`role.host.copy.name`)
//! host.<field>         the element it is hosted in (`role.host.<field>`)
//! storey, tag, class   from its record and its tag
//! pset.<set>.<prop>    a property, the type's default under the copy's own
//! ifc.<attr>           a record attribute (name, description, object_type, tag, predefined_type)
//! qty.<column>         the takeoff: area_m2, volume_m3, metrado, unit
//! record.<path>        any record value, by dotted path
//! symbol.name          the template's plan symbol part's name
//! count                how many copies a row is (each-type rows)
//! source               the linked file a row comes from
//! ```

/// A parsed field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    CopyName,
    TypeName,
    TemplateName,
    Param(String),
    /// What a role took; `host` is the hosted role.
    Role(String, Box<Field>),
    Storey,
    Tag,
    Class,
    Pset(String, String),
    Ifc(String),
    Qty(String),
    Record(Vec<String>),
    SymbolName,
    Count,
    Source,
}

/// Record attributes a cell may edit (`record_inspector.edit` fields).
pub(crate) const IFC_EDITABLE: &[&str] = &["name", "description", "object_type", "tag", "predefined_type"];

/// Takeoff columns (`core/bim.py` `quantities_csv`).
pub(crate) const QUANTITIES: &[&str] = &["area_m2", "volume_m3", "metrado", "unit"];

fn word(part: Option<&str>, what: &str) -> Result<String, String> {
    match part {
        Some(p) if !p.trim().is_empty() => Ok(p.trim().to_owned()),
        _ => Err(format!("Name the {what}")),
    }
}

impl Field {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (head, rest) = match text.split_once('.') {
            Some((h, r)) => (h, Some(r)),
            None => (text, None),
        };
        let field = match (head, rest) {
            ("copy", Some("name")) | ("name", None) => Field::CopyName,
            ("type", Some("name")) | ("type", None) => Field::TypeName,
            ("template", Some("name")) | ("template", None) => Field::TemplateName,
            ("param", r) => Field::Param(word(r, "parameter")?),
            ("host", Some(r)) => Field::Role("host".into(), Box::new(Self::inner(r)?)),
            ("role", Some(r)) => {
                let (role, inner) = r.split_once('.').ok_or("Name what the role took: role.<key>.copy.name")?;
                Field::Role(word(Some(role), "role")?, Box::new(Self::inner(inner)?))
            }
            ("storey", None) => Field::Storey,
            ("tag", None) => Field::Tag,
            ("class", None) => Field::Class,
            ("pset", Some(r)) => {
                let (set, prop) = r.split_once('.').ok_or("Name the property: pset.<set>.<property>")?;
                Field::Pset(word(Some(set), "property set")?, word(Some(prop), "property")?)
            }
            ("ifc", r) => Field::Ifc(word(r, "attribute")?),
            ("qty", r) => {
                let q = word(r, "quantity")?;
                if !QUANTITIES.contains(&q.as_str()) {
                    return Err(format!("qty.{q} is not a takeoff column ({})", QUANTITIES.join(", ")));
                }
                Field::Qty(q)
            }
            ("record", r) => Field::Record(word(r, "record path")?.split('.').map(str::to_owned).collect()),
            ("symbol", Some("name")) => Field::SymbolName,
            ("count", None) => Field::Count,
            ("source", None) => Field::Source,
            _ => return Err(format!("“{text}” is not a schedule field")),
        };
        Ok(field)
    }

    /// A field read on a role's element: no counts, sources or roles of roles.
    fn inner(text: &str) -> Result<Self, String> {
        match Self::parse(text)? {
            Field::Count | Field::Source | Field::Role(..) => Err(format!("{text} cannot be read through a role")),
            f => Ok(f),
        }
    }

    /// The field as written (`param.W`).
    pub(crate) fn text(&self) -> String {
        match self {
            Field::CopyName => "copy.name".into(),
            Field::TypeName => "type.name".into(),
            Field::TemplateName => "template.name".into(),
            Field::Param(k) => format!("param.{k}"),
            Field::Role(r, f) => format!("role.{r}.{}", f.text()),
            Field::Storey => "storey".into(),
            Field::Tag => "tag".into(),
            Field::Class => "class".into(),
            Field::Pset(s, p) => format!("pset.{s}.{p}"),
            Field::Ifc(a) => format!("ifc.{a}"),
            Field::Qty(q) => format!("qty.{q}"),
            Field::Record(p) => format!("record.{}", p.join(".")),
            Field::SymbolName => "symbol.name".into(),
            Field::Count => "count".into(),
            Field::Source => "source".into(),
        }
    }

    /// A title for a column that names none: "Width" for `param.W` comes
    /// from the template, so here only the field's own words.
    pub(crate) fn title(&self) -> String {
        match self {
            Field::CopyName => "Name".into(),
            Field::TypeName => "Type".into(),
            Field::TemplateName => "Component".into(),
            Field::Param(k) => k.clone(),
            Field::Role(r, f) => format!("{} {}", capital(r), f.title().to_lowercase()),
            Field::Storey => "Storey".into(),
            Field::Tag => "Tag".into(),
            Field::Class => "Class".into(),
            Field::Pset(_, p) => p.clone(),
            Field::Ifc(a) => capital(&a.replace('_', " ")),
            Field::Qty(q) => match q.as_str() {
                "area_m2" => "Area".into(),
                "volume_m3" => "Volume".into(),
                "metrado" => "Quantity".into(),
                _ => "Unit".into(),
            },
            Field::Record(p) => p.last().cloned().unwrap_or_default(),
            Field::SymbolName => "Symbol".into(),
            Field::Count => "Count".into(),
            Field::Source => "Source".into(),
        }
    }

    /// Whether reading it needs the takeoff (geometry).
    pub(crate) fn needs_quantities(&self) -> bool {
        match self {
            Field::Qty(_) => true,
            Field::Role(_, f) => f.needs_quantities(),
            _ => false,
        }
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grammar_reads_and_writes_back() {
        for text in ["copy.name", "type.name", "template.name", "param.W", "role.host.copy.name", "storey", "tag", "class",
                     "pset.Pset_DoorCommon.FireRating", "ifc.description", "qty.area_m2", "record.storey", "symbol.name", "count", "source"] {
            assert_eq!(Field::parse(text).unwrap().text(), text, "{text}");
        }
        assert_eq!(Field::parse("host.type.name").unwrap(), Field::Role("host".into(), Box::new(Field::TypeName)));
        assert_eq!(Field::parse("record.a.b").unwrap(), Field::Record(vec!["a".into(), "b".into()]));
        assert!(Field::parse("param.").unwrap_err().contains("parameter"));
        assert!(Field::parse("qty.weight").unwrap_err().contains("takeoff"));
        assert!(Field::parse("host.count").is_err());
        assert!(Field::parse("door.width").unwrap_err().contains("not a schedule field"));
        assert_eq!(Field::parse("role.host.class").unwrap().title(), "Host class");
        assert!(Field::parse("host.qty.area_m2").unwrap().needs_quantities());
    }
}
