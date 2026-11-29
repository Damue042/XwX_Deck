//! Agent delegation hints are advisory. Cycles use conservative depth; project
//! edits touch only the conventional [agents].max_depth line.
use super::*;
use std::collections::{BTreeMap, HashMap};
pub(super) fn depth(agents: impl Iterator<Item = adapters::Agent>) -> Option<usize> {
    let nodes: BTreeMap<_, _> = agents.map(|a| (a.name.clone(), a)).collect();
    let edges: HashMap<_, Vec<_>> = nodes
        .iter()
        .map(|(name, a)| {
            (
                name.clone(),
                if a.forbids {
                    vec![]
                } else {
                    a.children
                        .iter()
                        .filter(|c| *c != name && nodes.contains_key(*c))
                        .cloned()
                        .collect()
                },
            )
        })
        .collect();
    fn longest(
        name: &str,
        edges: &HashMap<String, Vec<String>>,
        stack: &mut HashSet<String>,
        memo: &mut HashMap<String, usize>,
    ) -> std::result::Result<usize, ()> {
        if stack.contains(name) {
            return Err(());
        }
        if let Some(n) = memo.get(name) {
            return Ok(*n);
        }
        stack.insert(name.into());
        let mut length = 1;
        for child in &edges[name] {
            length = length.max(1 + longest(child, edges, stack, memo)?);
        }
        stack.remove(name);
        memo.insert(name.into(), length);
        Ok(length)
    }
    let mut visited = HashSet::new();
    let mut result = None;
    for name in nodes.keys() {
        if visited.contains(name) {
            continue;
        }
        let mut pending = vec![name.clone()];
        let mut component = vec![];
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            component.push(name.clone());
            pending.extend(edges[&name].clone());
            for (parent, children) in &edges {
                if children.contains(&name) {
                    pending.push(parent.clone());
                }
            }
        }
        if !component.iter().any(|name| nodes[name].allows_any) {
            continue;
        }
        let mut memo = HashMap::new();
        let lengths = component
            .iter()
            .map(|name| longest(name, &edges, &mut HashSet::new(), &mut memo))
            .collect::<std::result::Result<Vec<_>, _>>();
        let max = lengths
            .map(|v| v.into_iter().max().unwrap_or(2).clamp(2, 5))
            .unwrap_or(2);
        result = Some(result.unwrap_or(2).max(max));
    }
    result
}
pub(super) fn merge(existing: Option<&[u8]>, required: usize) -> Result<Vec<u8>> {
    let decoded = std::str::from_utf8(existing.unwrap_or_default())
        .map_err(|_| "项目 .codex/config.toml 不是 UTF-8，已保留")?;
    let bom = decoded.starts_with('\u{feff}');
    let text = decoded.trim_start_matches('\u{feff}');
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let normalized = text.replace("\r\n", "\n");
    let document: DocumentMut = normalized
        .parse()
        .map_err(|_| "项目 .codex/config.toml 无法解析，已保留")?;
    let current = document.get("agents").and_then(|a| a.get("max_depth"));
    let current = current
        .map(|v| {
            v.as_integer()
                .filter(|n| *n >= 1)
                .ok_or("agents.max_depth 必须为正整数，未修改")
        })
        .transpose()?;
    if current.is_some_and(|n| n >= required as i64) {
        return Ok(decoded.as_bytes().to_vec());
    }
    let mut lines: Vec<String> = normalized.lines().map(str::to_owned).collect();
    let header = lines.iter().position(|l| {
        regex::Regex::new(r"^\s*\[\s*agents\s*\]\s*(?:#.*)?$")
            .unwrap()
            .is_match(l)
    });
    if let Some(header) = header {
        let end = (header + 1..lines.len())
            .find(|i| lines[*i].trim_start().starts_with('['))
            .unwrap_or(lines.len());
        if current.is_some() {
            let setting = (header + 1..end)
                .find(|i| {
                    regex::Regex::new(r"^\s*max_depth\s*=")
                        .unwrap()
                        .is_match(&lines[*i])
                })
                .ok_or("agents.max_depth 使用非标准布局，请手动改为 [agents] 表")?;
            let matcher =
                regex::Regex::new(r"^(\s*max_depth\s*=\s*)[+-]?\d(?:_?\d)*(\s*(?:#.*)?)$").unwrap();
            let c = matcher
                .captures(&lines[setting])
                .ok_or("无法安全定位 max_depth，已保留")?;
            lines[setting] = format!("{}{required}{}", &c[1], &c[2]);
        } else {
            lines.insert(header + 1, format!("max_depth = {required}"));
        }
    } else if document.get("agents").is_some() {
        return Err("agents 使用内联表、点分键或引号布局，请手动改为标准 [agents] 表".into());
    } else {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(["[agents]".into(), format!("max_depth = {required}")]);
    }
    let output = format!(
        "{}{}{}",
        if bom { "\u{feff}" } else { "" },
        lines.join(newline),
        newline
    );
    let check: DocumentMut = output
        .trim_start_matches('\u{feff}')
        .parse()
        .map_err(|_| "项目配置往返校验失败")?;
    if check["agents"]["max_depth"].as_integer() != Some(required as i64) {
        return Err("项目配置字段校验失败".into());
    }
    Ok(output.into_bytes())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conventional_merge_preserves_comments_choices_and_layout() {
        let source=b"# keep\r\nmodel = \"choice\"\r\n[agents] # scope\r\nmax_depth = 2 # user note\r\nunknown = 9\r\n";
        let merged = merge(Some(source), 4).unwrap();
        assert_eq!(String::from_utf8(merged.clone()).unwrap(),"# keep\r\nmodel = \"choice\"\r\n[agents] # scope\r\nmax_depth = 4 # user note\r\nunknown = 9\r\n");
        assert_eq!(merge(Some(&merged), 2).unwrap(), merged);
        assert!(merge(Some(b"agents = { max_depth = 1 }\n"), 3).is_err());
        assert!(merge(Some(b"[agents]\nmax_depth = \"two\"\n"), 3).is_err());
    }
    #[test]
    fn advisory_graph_limits_and_cycles() {
        fn agent(name: &str, children: &str) -> adapters::Agent {
            adapters::parse_claude_agent(
                format!(
                    "---\nname: {name}\ndescription: Test\ntools: Agent, Agent({children})\n---\nTest\n"
                )
                .as_bytes(),
                &format!("{name}.md"),
            )
            .unwrap()
        }
        assert_eq!(
            depth(
                vec![
                    agent("one", "two"),
                    agent("two", "three"),
                    agent("three", "")
                ]
                .into_iter()
            ),
            Some(3)
        );
        assert_eq!(
            depth(vec![agent("one", "two"), agent("two", "one")].into_iter()),
            Some(2)
        );
    }
}
