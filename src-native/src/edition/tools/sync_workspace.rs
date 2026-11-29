use super::*;
use std::collections::VecDeque;
impl Sync {
    pub fn discover_workspace(&self, input: &Value) -> Result<Value> {
        let selected = match self.expand(text(input, "selectedPath")) {
            Ok(p) if p.is_dir() => p,
            _ => return Ok(Value::Null),
        };
        let mut queue = VecDeque::from([(selected.clone(), 0usize)]);
        let mut visited = 0;
        let mut found = None;
        if selected
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("AICodingConfig"))
        {
            found = Some(selected.clone());
        }
        while found.is_none() && visited < 256 {
            let Some((current, depth)) = queue.pop_front() else {
                break;
            };
            visited += 1;
            let Ok(entries) = fs::read_dir(current) else {
                continue;
            };
            let mut entries = entries.filter_map(|e| e.ok()).collect::<Vec<_>>();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if !entry
                    .file_type()
                    .is_ok_and(|k| k.is_dir() && !k.is_symlink())
                {
                    continue;
                }
                let path = entry.path();
                if entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("AICodingConfig")
                {
                    found = Some(path);
                    break;
                }
                if depth < 4 {
                    queue.push_back((path, depth + 1));
                }
            }
        }
        let Some(primary) = found else {
            return Ok(Value::Null);
        };
        let client = primary.parent().ok_or("来源缺少父目录")?;
        Ok(
            json!({"workspaceRoot":if selected==primary{client}else{&selected},"clientRoot":client,"primarySource":primary}),
        )
    }
}
