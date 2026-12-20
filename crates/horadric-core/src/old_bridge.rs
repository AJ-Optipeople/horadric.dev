//! The browser bridge an older plan suggested: an MCP server in
//! `.claude.json` running the Chrome DevTools MCP against the browser
//! pane's DevTools port, by hand (`npx chrome-devtools-mcp --browserUrl
//! http://127.0.0.1:<port>`) or through a `horadric-browser-mcp.js` that
//! read the port. The pane has no DevTools port any more and every session
//! has the built-in browser tools, so such a bridge only times out at each
//! session's start (`npx` alone can take longer than Claude Code waits).
//!
//! Only what is clearly that bridge comes out: a Chrome DevTools MCP the
//! user points at some other browser stays. And only those keys go, cut
//! out of the text, so the rest of a file Claude Code shares reads as it
//! did, byte for byte.

use serde_json::Value;

/// The name the bridge was registered under.
const NAME: &str = "horadric-browser";
/// The script that read the pane's port and started the DevTools MCP.
const SCRIPT: &str = "horadric-browser-mcp";
const DEVTOOLS_MCP: &str = "chrome-devtools-mcp";

/// Whether the MCP server `name`, configured as `server`, is the old
/// bridge to the pane. `ports` are DevTools ports an older Horadric is
/// known to have opened, when its port file is still about.
pub fn is_bridge(name: &str, server: &Value, ports: &[u16]) -> bool {
    let mut words: Vec<String> = Vec::new();
    let mut take = |s: &str| {
        words.extend(
            s.split_whitespace()
                .map(|w| w.replace('\\', "/").to_ascii_lowercase()),
        );
    };
    if let Some(c) = server["command"].as_str() {
        take(c);
    }
    for a in server["args"].as_array().into_iter().flatten() {
        if let Some(a) = a.as_str() {
            take(a);
        }
    }
    let runs = |what: &str| words.iter().any(|w| w.contains(what));
    if runs(SCRIPT) {
        return true;
    }
    if !runs(DEVTOOLS_MCP) {
        return false;
    }
    name.eq_ignore_ascii_case(NAME) || browser_port(&words).is_some_and(|p| ports.contains(&p))
}

/// The loopback port `--browserUrl` points the DevTools MCP at. A browser
/// elsewhere is never the pane.
fn browser_port(words: &[String]) -> Option<u16> {
    let url = words.iter().enumerate().find_map(|(i, w)| {
        for flag in ["--browserurl", "--browser-url"] {
            if let Some(v) = w.strip_prefix(flag).and_then(|r| r.strip_prefix('=')) {
                return Some(v.to_string());
            }
        }
        matches!(w.as_str(), "--browserurl" | "--browser-url" | "-u")
            .then(|| words.get(i + 1).cloned())
            .flatten()
    })?;
    let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
    let authority = rest.split('/').next()?;
    let (host, port) = authority.rsplit_once(':')?;
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
        .then(|| port.parse().ok())
        .flatten()
}

/// Where the bridge sits in `config`: `mcpServers.<name>` for the user's
/// own servers, `projects.<folder>.mcpServers.<name>` for a folder's.
pub fn bridges(config: &Value, ports: &[u16]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut look = |servers: &Value, prefix: &[&str]| {
        for (name, server) in servers.as_object().into_iter().flatten() {
            if is_bridge(name, server, ports) {
                let mut path: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
                path.push(name.clone());
                out.push(path);
            }
        }
    };
    look(&config["mcpServers"], &["mcpServers"]);
    for (folder, project) in config["projects"].as_object().into_iter().flatten() {
        look(&project["mcpServers"], &["projects", folder, "mcpServers"]);
    }
    out
}

/// `text`, a `.claude.json`, with the bridge cut out, and what was cut
/// for saying so. None when there is no bridge, or when the text is not
/// JSON this can cut safely.
pub fn forget(text: &str, ports: &[u16]) -> Option<(String, Vec<String>)> {
    let config: Value = serde_json::from_str(text).ok()?;
    let paths = bridges(&config, ports);
    if paths.is_empty() {
        return None;
    }
    let out = without(text, &config, &paths)?;
    let said = paths
        .iter()
        .map(|p| match p.as_slice() {
            [_, folder, _, name] => format!("{name} ({folder})"),
            p => p.last().cloned().unwrap_or_default(),
        })
        .collect();
    Some((out, said))
}

/// `text` less the members at `paths`, checked against `config` less the
/// same: a cut that came out any other way is not written.
fn without(text: &str, config: &Value, paths: &[Vec<String>]) -> Option<String> {
    let mut out = text.to_string();
    let mut want = config.clone();
    for path in paths {
        let (from, to) = member_cut(&out, path)?;
        out.replace_range(from..to, "");
        let (last, parents) = path.split_last()?;
        let mut at = &mut want;
        for key in parents {
            at = at.get_mut(key)?;
        }
        at.as_object_mut()?.remove(last);
    }
    let got: Value = serde_json::from_str(&out).ok()?;
    (got == want).then_some(out)
}

struct Member {
    key: usize,
    value: usize,
    end: usize,
}

/// The bytes to cut to take the member at `path` out, with the comma and
/// line break that went with it.
fn member_cut(text: &str, path: &[String]) -> Option<(usize, usize)> {
    let b = text.as_bytes();
    let (last, parents) = path.split_last()?;
    let mut open = ws(b, 0);
    for key in parents {
        open = members(text, open)?
            .into_iter()
            .find(|(k, _)| k == key)?
            .1
            .value;
    }
    let list = members(text, open)?;
    let at = list.iter().position(|(k, _)| k == last)?;
    let me = &list[at].1;
    Some(match (at.checked_sub(1), list.get(at + 1)) {
        (_, Some((_, next))) => (me.key, next.key),
        (Some(before), None) => (list[before].1.end, me.end),
        (None, None) => (open + 1, me.end),
    })
}

/// The members of the object whose `{` is at `open`, by key.
fn members(text: &str, open: usize) -> Option<Vec<(String, Member)>> {
    let b = text.as_bytes();
    if b.get(open) != Some(&b'{') {
        return None;
    }
    let mut out = Vec::new();
    let mut i = ws(b, open + 1);
    if b.get(i) == Some(&b'}') {
        return Some(out);
    }
    loop {
        let key = i;
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let key_end = string_end(b, i)?;
        let name: String = serde_json::from_str(&text[key..key_end]).ok()?;
        i = ws(b, key_end);
        if b.get(i) != Some(&b':') {
            return None;
        }
        let value = ws(b, i + 1);
        let end = value_end(b, value)?;
        out.push((name, Member { key, value, end }));
        i = ws(b, end);
        match b.get(i)? {
            b',' => i = ws(b, i + 1),
            b'}' => return Some(out),
            _ => return None,
        }
    }
}

fn ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// Just past the string whose `"` is at `i`.
fn string_end(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

/// Just past the value starting at `i`.
fn value_end(b: &[u8], i: usize) -> Option<usize> {
    match b.get(i)? {
        b'"' => string_end(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = string_end(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        _ => {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']') && !b[j].is_ascii_whitespace()
            {
                j += 1;
            }
            Some(j)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"{
  "numStartups": 12,
  "mcpServers": {
    "horadric-browser": {
      "type": "stdio",
      "command": "node",
      "args": [
        "C:\\Users\\a\\.claude\\horadric-browser-mcp.js"
      ],
      "env": {}
    },
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"]
    }
  },
  "projects": {
    "C:/Users/a": {
      "allowedTools": [],
      "mcpServers": {
        "horadric-browser": {
          "type": "stdio",
          "command": "npx",
          "args": ["-y", "chrome-devtools-mcp@latest", "--browserUrl", "http://127.0.0.1:57835"]
        }
      },
      "hasTrustDialogAccepted": true
    },
    "C:/code/site": {
      "mcpServers": {
        "chrome": {
          "command": "npx",
          "args": ["chrome-devtools-mcp@latest", "--browserUrl", "http://127.0.0.1:9222"]
        },
        "pane": {
          "command": "cmd",
          "args": ["/c", "npx", "-y", "chrome-devtools-mcp@latest", "--browser-url=http://localhost:57835"]
        }
      }
    }
  }
}
"#;

    const WITHOUT: &str = r#"{
  "numStartups": 12,
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"]
    }
  },
  "projects": {
    "C:/Users/a": {
      "allowedTools": [],
      "mcpServers": {
      },
      "hasTrustDialogAccepted": true
    },
    "C:/code/site": {
      "mcpServers": {
        "chrome": {
          "command": "npx",
          "args": ["chrome-devtools-mcp@latest", "--browserUrl", "http://127.0.0.1:9222"]
        }
      }
    }
  }
}
"#;

    #[test]
    fn the_old_bridge_comes_out_and_nothing_else_moves() {
        let (out, said) = forget(CONFIG, &[57835]).unwrap();
        assert_eq!(out, WITHOUT);
        assert_eq!(
            said,
            [
                "horadric-browser",
                "horadric-browser (C:/Users/a)",
                "pane (C:/code/site)"
            ]
        );
        assert!(forget(&out, &[57835]).is_none());
    }

    #[test]
    fn a_devtools_mcp_on_another_browser_stays() {
        let (out, _) = forget(CONFIG, &[]).unwrap();
        assert!(out.contains("\"pane\""));
        assert!(out.contains("127.0.0.1:9222"));
        let mine = serde_json::json!({
            "command": "npx",
            "args": ["chrome-devtools-mcp@latest", "--browserUrl", "http://192.168.1.4:57835"]
        });
        assert!(!is_bridge("chrome", &mine, &[57835]));
        let other = serde_json::json!({"command": "node", "args": ["server.js"]});
        assert!(!is_bridge("horadric-browser", &other, &[]));
    }

    #[test]
    fn crlf_one_line_and_tricky_strings_cut_cleanly() {
        let crlf = CONFIG.replace('\n', "\r\n");
        let (out, _) = forget(&crlf, &[57835]).unwrap();
        assert_eq!(out, WITHOUT.replace('\n', "\r\n"));

        let line = r#"{"a":"}\"{[","mcpServers":{"horadric-browser":{"command":"node","args":["x/horadric-browser-mcp.js"]}},"z":[1,{"b":"]"}]}"#;
        let (out, _) = forget(line, &[]).unwrap();
        assert_eq!(out, r#"{"a":"}\"{[","mcpServers":{},"z":[1,{"b":"]"}]}"#);

        let escaped = r#"{"mcpServers":{"x":1,"horadric-browser":{"command":"npx","args":["chrome-devtools-mcp"]}}}"#;
        let (out, said) = forget(escaped, &[]).unwrap();
        assert_eq!(out, r#"{"mcpServers":{"x":1}}"#);
        assert_eq!(said, ["horadric-browser"]);

        let bom = format!("\u{feff}{CONFIG}");
        assert!(forget(&bom, &[57835]).is_none());
    }

    #[test]
    fn a_file_without_the_bridge_is_left_alone() {
        assert!(forget(WITHOUT, &[57835]).is_none());
        assert!(forget("not json", &[]).is_none());
        assert!(forget("{}", &[]).is_none());
    }
}
