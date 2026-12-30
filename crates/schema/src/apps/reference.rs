//! What someone writing a pack reads first, often an AI over MCP: a guide, a small pack that works, and the language
//! by section.

/// How a pack is written, and what goes wrong most.
pub const GUIDE: &str = include_str!("reference/pack.md");

/// A whole pack, each file by its path. The tests save it on two samples.
pub const EXAMPLE: [(&str, &str); 2] = [("ontology.yaml", include_str!("reference/ontology.yaml")), ("app.yaml", include_str!("reference/app.yaml"))];

/// The language's sections, by title.
pub fn sections() -> Vec<&'static str> {
    parts().map(|(title, _)| title).collect()
}

/// One section of the language, by its title in any case, or `None`.
pub fn section(title: &str) -> Option<&'static str> {
    parts().find(|(t, _)| t.eq_ignore_ascii_case(title.trim())).map(|(_, text)| text)
}

/// Each `## 5. The logic language` with what's under it.
fn parts() -> impl Iterator<Item = (&'static str, &'static str)> {
    sepia_ontology::SPEC.split("\n## ").skip(1).filter_map(|part| Some((part.lines().next()?.split_once(". ")?.1.trim(), part.trim_end())))
}
