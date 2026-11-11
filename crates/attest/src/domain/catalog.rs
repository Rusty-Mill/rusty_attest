//! Declaring predicates and entities, and finding near matches.

use super::index::Index;
use super::object::{Entity, Kind, Predicate, ValueType};
use super::refusal::Refusal;

/// What a declaration does once validated.
#[derive(Debug, PartialEq)]
pub enum Declared {
    /// New; append it.
    New,
    /// Identical to what exists; nothing to write.
    Existing,
}

/// Checks a catalog id: 1-128 chars of `[a-z0-9_.:-]`, starting with a
/// letter, and not shaped like an object id such as `as_12` (D33, D41).
pub fn check_id(id: &str, field: &str) -> Result<(), Refusal> {
    if is_object_id(id) {
        return Err(Refusal::new(
            "bad_id",
            field,
            "ids shaped like ev_1, as_1, dv_1, in_1 or cm_1 are reserved",
        ));
    }
    let ok = id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.:-".contains(c));
    if ok {
        return Ok(());
    }
    Err(Refusal::new(
        "bad_id",
        field,
        "ids are 1-128 chars of a-z, 0-9, _ . : - and start with a letter, such as \"boiling_point\"",
    ))
}

/// Whether `id` has the reserved form `(ev|as|dv|in|cm)_<digits>`.
pub fn is_object_id(id: &str) -> bool {
    Kind::OBJECTS
        .iter()
        .chain([&Kind::Commit])
        .filter_map(|k| k.prefix())
        .any(|p| {
            id.strip_prefix(p)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Validates a predicate declaration.
pub fn declare_predicate(
    index: &Index,
    p: &Predicate,
    allow_similar: bool,
) -> Result<Declared, Refusal> {
    check_id(&p.id, "id")?;
    if p.unit.is_some() && p.value_type != ValueType::Number {
        return Err(Refusal::new(
            "bad_value",
            "unit",
            "a unit is only allowed for value_type number",
        ));
    }
    if let Some(existing) = index.predicate(&p.id) {
        if existing == p {
            return Ok(Declared::Existing);
        }
        return Err(Refusal::new(
            "exists",
            "id",
            "a different predicate with this id exists; choose another id",
        ));
    }
    if index.entity(&p.id).is_some() {
        return Err(Refusal::new(
            "exists",
            "id",
            "an entity has this id; predicates and entities share one namespace",
        ));
    }
    let near = near_matches(&p.id, index.predicates().map(|q| q.id.as_str()));
    if !near.is_empty() && !allow_similar {
        return Err(Refusal::new(
            "near_match",
            "id",
            "similar predicates exist; use one of near_matches, or set allow_similar to true",
        )
        .with_near(near));
    }
    Ok(Declared::New)
}

/// Validates an entity declaration.
pub fn declare_entity(index: &Index, e: &Entity) -> Result<Declared, Refusal> {
    check_id(&e.id, "id")?;
    if let Some(existing) = index.entity(&e.id) {
        if existing == e {
            return Ok(Declared::Existing);
        }
        return Err(Refusal::new(
            "exists",
            "id",
            "a different entity with this id exists; choose another id",
        ));
    }
    if index.predicate(&e.id).is_some() {
        return Err(Refusal::new(
            "exists",
            "id",
            "a predicate has this id; predicates and entities share one namespace",
        ));
    }
    for (i, alias) in std::iter::once(&e.id).chain(&e.aliases).enumerate() {
        if let Some(owner) = index.resolve_alias(alias) {
            let field = if i == 0 {
                "id".to_string()
            } else {
                format!("aliases[{}]", i - 1)
            };
            return Err(Refusal::new(
                "alias_taken",
                field,
                format!("already names entity `{owner}`"),
            ));
        }
    }
    Ok(Declared::New)
}

/// Names equal to `name` after normalising, or within edit distance 2.
pub fn near_matches<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let key = normalise(name);
    let mut near: Vec<String> = names
        .filter(|n| {
            let other = normalise(n);
            other == key || (key.len() >= 4 && other.len() >= 4 && distance(&key, &other) <= 2)
        })
        .map(str::to_string)
        .collect();
    near.sort();
    near.truncate(5);
    near
}

fn normalise(name: &str) -> String {
    name.chars()
        .filter(|c| !"_-. :".contains(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Levenshtein distance.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            let next = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_near_names() {
        let names = ["boiling_point", "melting_point", "mass"];
        assert_eq!(
            near_matches("BoilingPoint", names.into_iter()),
            vec!["boiling_point"]
        );
        assert_eq!(
            near_matches("boiling_pont", names.into_iter()),
            vec!["boiling_point"]
        );
        assert!(near_matches("density", names.into_iter()).is_empty());
        assert!(near_matches("ma", ["mb"].into_iter()).is_empty());
    }

    #[test]
    fn checks_ids() {
        assert!(check_id("boiling_point", "id").is_ok());
        assert!(check_id("a.b:c-d_1", "id").is_ok());
        for bad in ["", "1abc", "Abc", "a b", "as_12", "cm_1", &"a".repeat(129)] {
            assert!(check_id(bad, "id").is_err(), "{bad}");
        }
    }

    #[test]
    fn levenshtein() {
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("same", "same"), 0);
    }
}
