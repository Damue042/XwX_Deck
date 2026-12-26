use super::*;
impl Sync {
    pub fn discover_workspace(&self, input: &Value) -> Result<Value> {
        let mut cache = PathCache::default();
        let anchor = match self.resolve_anchor(text(input, "selectedPath"), Some(&mut cache)) {
            Ok(anchor) if anchor.root.is_dir() => anchor,
            _ => return Ok(Value::Null),
        };
        let selected = anchor.root;
        let isolated_root = if self.isolated {
            self.canonical_app_root(Some(&mut cache)).ok()
        } else {
            None
        };
        let mut visited_canon = HashSet::new();
        visited_canon.insert(normalize_canonical_key(&anchor.canonical));
        let mut queue = vec![(selected.clone(), 0usize)];
        let mut head = 0usize;
        let mut visited = 0;
        let mut found = None;
        if selected
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("AICodingConfig"))
        {
            found = Some(selected.clone());
        }
        while found.is_none() && visited < 256 && head < queue.len() {
            let (current, depth) = queue[head].clone();
            head += 1;
            visited += 1;
            let Ok(entries) = fs::read_dir(current) else {
                continue;
            };
            let mut paths = entries
                .filter_map(|e| e.ok().map(|entry| entry.path()))
                .collect::<Vec<_>>();
            paths.sort();
            for path in paths {
                if !fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
                    continue;
                }
                let Ok(canon) = fs::canonicalize(&path) else {
                    continue;
                };
                if isolated_root
                    .as_deref()
                    .is_some_and(|root| !canonical_starts_with(&canon, root))
                {
                    continue;
                }
                if path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("AICodingConfig"))
                {
                    found = Some(path);
                    break;
                }
                if depth < 4 && visited_canon.insert(normalize_canonical_key(&canon)) {
                    queue.push((path, depth + 1));
                }
            }
        }
        let Some(primary) = found else {
            return Ok(Value::Null);
        };
        let parent = primary.parent().ok_or("来源缺少父目录")?;
        Ok(json!({
            "workspaceRoot": if selected == primary { parent } else { &selected },
            "clientRoot": parent,
            "primarySource": primary
        }))
    }
}
