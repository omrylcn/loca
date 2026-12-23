//! Media never decodes: no Opus codec crate is in loca-media's dependency tree, read from the workspace's Cargo.lock.
use std::collections::{BTreeMap, BTreeSet};

/// Each package of the lock file and the names it depends on (a version suffix dropped).
fn lock_graph() -> BTreeMap<String, Vec<String>> {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("the workspace Cargo.lock");
    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name = String::new();
    let mut in_deps = false;
    for line in lock.lines().map(str::trim) {
        if line == "[[package]]" {
            in_deps = false;
        } else if let Some(n) = line.strip_prefix("name = ") {
            name = n.trim_matches('"').to_string();
            graph.entry(name.clone()).or_default();
        } else if line.starts_with("dependencies = [") {
            in_deps = !line.ends_with(']');
        } else if in_deps && line == "]" {
            in_deps = false;
        } else if in_deps {
            let dep = line.trim_matches(|c| c == '"' || c == ',');
            let dep = dep.split_whitespace().next().unwrap_or(dep).to_string();
            graph.entry(name.clone()).or_default().push(dep);
        }
    }
    graph
}

#[test]
fn no_opus_codec_is_in_the_media_process() {
    let graph = lock_graph();
    let mut seen = BTreeSet::new();
    let mut todo = vec!["loca-media".to_string()];
    while let Some(crate_name) = todo.pop() {
        if seen.insert(crate_name.clone()) {
            todo.extend(graph.get(&crate_name).cloned().unwrap_or_default());
        }
    }
    assert!(
        seen.contains("str0m"),
        "the walk found media's dependencies: {seen:?}"
    );
    let codecs: Vec<&String> = seen.iter().filter(|c| c.contains("opus")).collect();
    assert!(
        codecs.is_empty(),
        "media must not decode, yet it depends on {codecs:?}"
    );
}
