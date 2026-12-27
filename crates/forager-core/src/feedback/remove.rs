//! Takes out of Forager's log what must not be in a public report. The log
//! has text that is not Forager's own (what hivectl printed, addresses, paths),
//! so a line is searched for what looks like a secret or a name, and where
//! that is not clear it goes. What a rule put in is not looked at by the next.

use regex::{Captures, Regex};
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

/// What Forager knows to be private, to be found in the log.
#[derive(Default)]
pub struct Private {
    pub homes: Vec<String>,
    /// The user's name on this computer, and the computer's.
    pub user: Vec<String>,
    pub computer: Vec<String>,
    pub logins: Vec<String>,
    /// The addresses of hives and hubs, without `https://`.
    pub addresses: Vec<String>,
    pub hives: Vec<String>,
    pub relays: Vec<String>,
    pub repositories: Vec<String>,
}

enum Part {
    /// Text the next rules still look at.
    Text(String),
    /// What stands for something that was taken out.
    Done(String),
}
use Part::{Done, Text};

fn done(text: impl Into<String>) -> Option<Vec<Part>> {
    Some(vec![Done(text.into())])
}

/// A pattern of this file, compiled once.
macro_rules! pattern {
    ($pattern:expr) => {{
        static PATTERN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a pattern"));
        &*PATTERN
    }};
}

/// Give each match of `pattern` to `with`, which says what stands there
/// instead, or `None` to leave it.
fn each(
    parts: Vec<Part>,
    pattern: &Regex,
    mut with: impl FnMut(&str, &Captures) -> Option<Vec<Part>>,
) -> Vec<Part> {
    let mut out = Vec::new();
    for part in parts {
        let Text(text) = part else {
            out.push(part);
            continue;
        };
        let mut from = 0;
        for found in pattern.captures_iter(&text) {
            let whole = found.get(0).expect("a match");
            if let Some(instead) = with(&text, &found) {
                out.push(Text(text[from..whole.start()].to_string()));
                out.extend(instead);
                from = whole.end();
            }
        }
        out.push(Text(text[from..].to_string()));
    }
    out
}

/// Put `label` in place of `word` wherever it stands as a word of its own.
fn word(parts: Vec<Part>, word: &str, label: &str) -> Vec<Part> {
    if word.trim().is_empty() {
        return parts;
    }
    let pattern = Regex::new(&format!("(?i){}", regex::escape(word))).expect("a word");
    each(parts, &pattern, |text, found| {
        let whole = found.get(0)?;
        let before = text[..whole.start()].chars().next_back();
        let after = text[whole.end()..].chars().next();
        let joined = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if joined(before) || joined(after) || in_a_code(text, whole.range()) {
            None
        } else {
            done(label)
        }
    })
}

/// Whether the word at `at` is a part of a reason code, as WORK in NO_WORK.
fn in_a_code(text: &str, at: std::ops::Range<usize>) -> bool {
    let part = |c: char| c.is_ascii_uppercase() || c == '_';
    let start = text[..at.start].trim_end_matches(part).len();
    let end = text.len() - text[at.end..].trim_start_matches(part).len();
    let more = text[start..at.start].contains('_') || text[at.end..end].contains('_');
    more && text[start..end].chars().all(part)
}

/// Take out what is shaped like a credential.
fn credentials(mut parts: Vec<Part>) -> Vec<Part> {
    for shape in [
        pattern!(r"(?s)-----BEGIN[^-]*-----.*?(?:-----END[^-]*-----|\z)"),
        // An address with a user name or a password in it.
        pattern!(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s/@"'<>]*@[^\s"'<>]*"#),
        pattern!(r"(?i)\b(?:proxy-)?authorization\b.*"),
        pattern!(r"(?i)\b(?:bearer|basic)\s+[a-z0-9._~+/=-]{6,}"),
        // GitHub; Anthropic and OpenAI; Google; others with a prefix; JWT.
        pattern!(r"(?:gh[a-z]_|github_pat_)[A-Za-z0-9_]{8,}"),
        pattern!(r"\bsk-[A-Za-z0-9_-]{8,}"),
        pattern!(r"\bAIza[\w-]{10,}|\bya29\.[\w.-]+|\b1//[\w-]{10,}|\bGOCSPX-[\w-]+"),
        pattern!(r"\b(?:xox[a-z]-|glpat-|hf_|npm_|pypi-|AKIA|ASIA)[\w-]{8,}"),
        pattern!(r"\beyJ[\w-]{4,}(?:\.[\w-]*)*"),
    ] {
        parts = each(parts, shape, |_, _| done("[secret removed]"));
    }
    // name=value and "name": "value" for a name a secret has, and --name value.
    let named = [
        pattern!(
            r#"(?ix)([\w.-]*(?:token|secret|passw|pwd|passphrase|credential|cookie|api[_-]?key|access[_-]?key
                |private[_-]?key|session[_-]?id|signature)[\w.-]*["']?\s*[=:]\s*)(?:"[^"]*"?|'[^']*'?|[^\s,;&]+)"#
        ),
        pattern!(r"(?i)(--?[\w-]*(?:token|secret|password|passphrase|key)\s+)\S+"),
    ];
    for shape in named {
        parts = each(parts, shape, |_, found| {
            Some(vec![
                Done(found[1].to_string()),
                Done("[secret removed]".into()),
            ])
        });
    }
    parts
}

/// Whether `run` is a long string of the kind a program makes up, not a word,
/// a reason code or a model's name.
fn is_random(run: &str) -> bool {
    let digits = |text: &str| text.bytes().filter(u8::is_ascii_digit).count();
    let odd = run
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|piece| {
            let letters = piece.len() - digits(piece);
            let capitals = piece.bytes().skip(1).filter(u8::is_ascii_uppercase).count();
            (piece.len() >= 12 && digits(piece) > 0 && letters > 0)
                || (piece.len() >= 14 && letters == 0)
                || (piece.len() >= 20 && capitals > 0 && capitals + 1 < letters)
                || piece.len() > 32
        });
    odd || (run.len() >= 32 && digits(run) >= 6)
}

/// Text without control characters, which could hide the start of a secret,
/// and without the colours a terminal program prints.
fn plain(text: &str) -> String {
    let colours = pattern!(r"\x1b\[[0-9;?]*[ -/]*[@-~]");
    let hidden = |c: char| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let text = colours
        .replace_all(text, "")
        .replace("\r\n", "\n")
        .replace('\t', " ");
    text.chars()
        .filter(|c| *c == '\n' || !(c.is_control() || hidden(*c)))
        .collect()
}

fn join(parts: Vec<Part>) -> String {
    let text = |part: Part| match part {
        Text(text) | Done(text) => text,
    };
    parts.into_iter().map(text).collect()
}

/// `text` as a contributor typed it, without anything shaped like a
/// credential. The rest is theirs to say.
pub fn typed(text: &str) -> String {
    join(credentials(vec![Text(plain(text))]))
}

/// `text` that notifies nobody and links to no issue when GitHub shows it.
fn harmless(text: &str) -> String {
    let text = pattern!(r"@([A-Za-z0-9])").replace_all(text, "@ $1");
    let text = pattern!(r"#(\d)").replace_all(&text, "# $1");
    pattern!(r"(?i)\bGH-(\d)")
        .replace_all(&text, "GH $1")
        .into_owned()
}

/// A fact about this computer, such as a version: one short line.
pub fn fact(text: &str) -> String {
    let line = typed(text).replace(['\n', '`', '<', '>'], " ");
    harmless(&line.trim().chars().take(80).collect::<String>())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Hive,
    Relay,
    Repository,
}

/// Words of Forager's own lines, which say nothing when they are also a name.
const OWN_WORDS: [&str; 5] = ["forager", "hive", "hivectl", "relay", "localhost"];

/// Takes out what is private, and gives a name the same number each time.
pub struct Removal {
    private: Private,
    /// Whether hives, relays and repositories keep their names.
    names: bool,
    /// Each name with what stands for it.
    known: Vec<(Kind, String, String)>,
}

impl Removal {
    pub fn new(mut private: Private, names: bool) -> Self {
        // Longest first, so that no part of a name is left.
        for list in [
            &mut private.homes,
            &mut private.user,
            &mut private.computer,
            &mut private.logins,
        ] {
            list.sort_by_key(|name| std::cmp::Reverse(name.len()));
        }
        let lists = [
            &mut private.hives,
            &mut private.relays,
            &mut private.repositories,
        ]
        .map(std::mem::take);
        let addresses = std::mem::take(&mut private.addresses);
        let mut removal = Self {
            private,
            names,
            known: Vec::new(),
        };
        for address in addresses {
            // An IPv6 address has more colons, and a rule of its own in `text`.
            let with_port = address.split_once(':');
            if let Some((name, _)) = with_port.filter(|(_, port)| !port.contains(':')) {
                removal.server(name);
            }
            removal.server(&address);
        }
        for (kind, list) in [Kind::Hive, Kind::Relay, Kind::Repository]
            .into_iter()
            .zip(lists)
        {
            for name in list {
                removal.label(kind, &name);
            }
        }
        removal
    }

    /// What stands for the hive or relay `name` in the report.
    pub fn name(&mut self, name: &str) -> String {
        let label = self.label(Kind::Relay, name);
        if self.names {
            self.text(name)
        } else if label.starts_with("hive") {
            // A hive's own relay has the hive's name.
            format!("the relay of {label}")
        } else {
            label
        }
    }

    fn label(&mut self, kind: Kind, name: &str) -> String {
        let name = name.trim();
        if let Some(known) = self
            .known
            .iter()
            .find(|known| known.1.eq_ignore_ascii_case(name))
        {
            return known.2.clone();
        }
        let number = |kind| {
            let labels = self
                .known
                .iter()
                .filter(|known| known.0 == kind)
                .map(|known| &known.2);
            labels.collect::<std::collections::HashSet<_>>().len() + 1
        };
        let label = match kind {
            Kind::Hive => format!("hive {}", number(kind)),
            Kind::Relay => format!("relay {}", number(kind)),
            Kind::Repository => format!("repository {}", number(kind)),
        };
        if !name.is_empty() {
            self.known.push((kind, name.to_string(), label.clone()));
        }
        label
    }

    /// Take `name` out as the address of a server, unless it says nothing.
    fn server(&mut self, name: &str) {
        let addresses = &mut self.private.addresses;
        let own = OWN_WORDS.iter().any(|own| own.eq_ignore_ascii_case(name));
        if name.len() > 2 && !own && !addresses.iter().any(|known| known == name) {
            addresses.push(name.to_string());
            // Longest first, as in `new`.
            addresses.sort_by_key(|name| std::cmp::Reverse(name.len()));
        }
    }

    /// Learn the names a line has where Forager writes one, also of a relay or
    /// a hive that is gone since.
    pub fn learn(&mut self, line: &str) {
        let hive = [
            pattern!(r"\bhivectl hives? [a-z-]+ ([^\s,-][^\s,]*)"),
            pattern!(r"\bwaiting for (.+?) to approve"),
            pattern!(r"\bfor hive (.+?) and tool"),
            pattern!(r"(\S+) is not one of your hives"),
            pattern!(r"(\S+) did not list the finished tasks"),
            pattern!(r#"(?i)\bhive ["'`]([^"'`]+)["'`]"#),
        ];
        let relay = [
            pattern!(r"\b(?:lending|relay start|relay stop) of (.+?): "),
            pattern!(r"\bthe relay ([^\s:]+?)'s "),
            pattern!(r"\bthe relay ([^\s:]+) (?:failed|take)\b"),
            pattern!(r"\bthe relay ([^\s:]+): "),
            pattern!(r"\brelay ([^\s:,]+)[:,] found running"),
            pattern!(r"\bthe relay ([^\s:]+) that was quit"),
            pattern!(r"\bthe relay (?:running )?for ([^\s:]+): "),
            pattern!(r"\bpaused task on (.+?): "),
            pattern!(r"\brelay status for (.+?): "),
            pattern!(r"\bhivectl relay [a-z-]+ ([^\s,-][^\s,]*)"),
            pattern!(r"--relay[ =]([^\s,]+)"),
            pattern!(r"/instances/([^/\s]+)"),
        ];
        // The name of a server without a dot. No other rule finds it where it
        // stands alone.
        let server = pattern!(
            r"(?i)\bhttps?://([a-z0-9][\w-]*)(?:[^\w.@-]|$)|\blookup ([a-z0-9][\w-]*)(?: on |:)"
        );
        for found in server.captures_iter(line) {
            if let Some(name) = found.get(1).or_else(|| found.get(2)) {
                self.server(name.as_str());
            }
        }
        for (kind, patterns) in [(Kind::Hive, &hive[..]), (Kind::Relay, &relay[..])] {
            for found in patterns
                .iter()
                .flat_map(|pattern| pattern.captures_iter(line))
            {
                // "the relay failed: …" names no relay.
                if &found[1] != "failed" {
                    self.label(kind, &found[1]);
                }
            }
        }
    }

    /// `text` without what is private. [`Self::learn`] has seen it before.
    pub fn text(&mut self, text: &str) -> String {
        let removed = |what: &'static str| move |_: &str, _: &Captures| done(what);
        let mut parts = credentials(vec![Text(plain(text))]);
        let url = pattern!(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s"'<>`)\]]+"#);
        parts = each(parts, url, |_, found| address(&found[0]));
        parts = each(
            parts,
            pattern!(r#"[^\s@"'<>(]+@[^\s@"'<>),]+"#),
            removed("[e-mail address removed]"),
        );

        let homes = self.private.homes.clone();
        let path = pattern!(r#"(^|[^\w/.~-])((?:~|/)[^\s"'`,;()<>|]*)"#);
        parts = each(parts, path, |_, found| {
            let mut parts = vec![Text(found[1].to_string())];
            parts.extend(shown_path(&found[2], &homes)?);
            Some(parts)
        });
        // A hive can be called like its server. It is told as a hive then.
        let is_a_hive = |name: &String| {
            let mut known = self.known.iter();
            known.any(|known| known.0 != Kind::Repository && known.1.eq_ignore_ascii_case(name))
        };
        let mut servers = self.private.addresses.clone();
        servers.retain(|name| !is_a_hive(name));
        for (names, label) in [
            (&self.private.logins, "[account removed]"),
            (&self.private.user, "[user removed]"),
            (&self.private.computer, "[computer removed]"),
            (&servers, "[address removed]"),
        ] {
            for name in names {
                parts = word(parts, name, label);
            }
        }
        parts = each(
            parts,
            pattern!(r"@[A-Za-z0-9][\w/-]*"),
            removed("[account removed]"),
        );
        parts = each(parts, pattern!(r"[\w.-]+(?:/[\w.-]+)+"), |text, found| {
            self.relative_path(text, found)
        });
        // Before the names, so that none is given its number inside one of these.
        let computer = pattern!(r"[A-Za-z0-9][\w-]*(?:\.[\w-]+)*\.[A-Za-z]{2,}(?::\d+)?");
        parts = each(parts, computer, |_, found| match &found[0] {
            program if is_program(program) => done(program),
            file if is_file(file) => None,
            _ => done("[address removed]"),
        });
        if !self.names {
            let mut known: Vec<_> = self
                .known
                .iter()
                .map(|(_, name, label)| (name, label))
                .collect();
            known.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
            for (name, label) in known {
                parts = word(parts, name, label);
            }
        }

        for number in [
            pattern!(r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b"),
            pattern!(
                r"(?i)\b(?:[0-9a-f]{0,4}:){4,7}[0-9a-f]{0,4}|\[[0-9a-f:]*::[0-9a-f:]*\]|\b[0-9a-f]{1,4}::[0-9a-f:]*\b"
            ),
        ] {
            parts = each(parts, number, removed("[address removed]"));
        }
        parts = each(
            parts,
            pattern!(r"\b[A-Z0-9]{4}-[A-Z0-9]{4}\b"),
            removed("[code removed]"),
        );
        parts = each(parts, pattern!(r"[A-Za-z0-9][\w+/=.-]{11,}"), |_, found| {
            if is_random(&found[0]) {
                done("[long code removed]")
            } else {
                None
            }
        });
        harmless(&join(parts))
    }

    /// What stands for `owner/name`, a repository, and for any longer path
    /// that does not start at the root.
    fn relative_path(&mut self, text: &str, found: &Captures) -> Option<Vec<Part>> {
        let whole = found.get(0)?;
        if text[..whole.start()].ends_with(['/', '~']) {
            return None;
        }
        let path = whole.as_str().trim_end_matches('.');
        let rest = Text(whole.as_str()[path.len()..].to_string());
        let (first, name) = path.split_once('/')?;
        // Debian's names for its system and its testing releases, not
        // repositories.
        let debian = ["GNU/Linux", "bookworm/sid", "trixie/sid", "forky/sid"];
        if debian.contains(&path) || ["crates", "src-tauri", "src"].contains(&first) {
            return None;
        }
        if first.contains('.') || name.contains('/') {
            return Some(vec![Done("[path removed]".into()), rest]);
        }
        let label = self.label(Kind::Repository, path);
        for part in [first, name] {
            // The owner and the name go where they stand alone too, unless
            // Forager's own lines have the word.
            let own = OWN_WORDS.contains(&part);
            let known = self
                .known
                .iter()
                .any(|known| known.1.eq_ignore_ascii_case(part));
            if part.len() > 2 && !own && !known {
                self.known
                    .push((Kind::Repository, part.to_string(), label.clone()));
            }
        }
        if self.names {
            None
        } else {
            Some(vec![Done(label), rest])
        }
    }
}

/// What stands for an address. Of all addresses only the ones Forager's own
/// checks for a new version use are left. One of a repository on GitHub, or of
/// an issue there, becomes the repository's name, for the next rules.
fn address(address: &str) -> Option<Vec<Part>> {
    let own = pattern!(
        r"^https://(?:api\.github\.com/repos/hivecommons/(?:forager|hive)/releases/|github\.com/hivecommons/hive/releases/download/|raw\.githubusercontent\.com/hivecommons/forager/main/)[\w./-]*:?$"
    );
    if own.is_match(address) && !address.contains("..") {
        return done(address);
    }
    let on_github = pattern!(
        r"^https?://(?:www\.|api\.)?github\.com/(?:repos/)?([\w-]+/[\w.-]+?)(?:/(?:issues|pull|pulls)/(\d+))?/?[.,;:]*$"
    );
    let Some(found) = on_github.captures(address) else {
        return done("[address removed]");
    };
    let number = found.get(2).map(|number| format!(" # {}", number.as_str()));
    Some(vec![
        Text(found[1].to_string()),
        Done(number.unwrap_or_default()),
    ])
}

/// What stands for the absolute path `path`: itself when it is one of the
/// system's or of Forager's and hivectl's own, with `~` for the home folder.
fn shown_path(path: &str, homes: &[String]) -> Option<Vec<Part>> {
    let any_home = pattern!(r"^(?:~|(?:/var)?/home/[^/]+|/root)(/.*)?$");
    let own = pattern!(
        r"^(/(?:\.config/(?:hive|forager)|\.local/state/forager|\.local/bin/hivectl|\.var/app/io\.github\.hivecommons\.Forager))(?:$|[/:.])"
    );
    let system = pattern!(
        r"^/(?:$|(?:usr|bin|app|etc|proc|dev|run/user/\d+/(?:forager|podman|docker))(?:$|[/:.]))"
    );
    let in_home = homes
        .iter()
        .filter(|home| home.len() > 1)
        .find_map(|home| path.strip_prefix(home.trim_end_matches('/')))
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', ':', '.']))
        .or_else(|| {
            Some(
                any_home
                    .captures(path)?
                    .get(1)
                    .map_or("", |rest| rest.as_str()),
            )
        });
    match in_home {
        Some(rest) => match own.captures(rest).filter(|_| !rest.contains("..")) {
            Some(found) => {
                let folder = &found[1];
                let below = Text(rest[folder.len()..].to_string());
                Some(vec![Done(format!("~{folder}")), below])
            }
            None => done("~/[path removed]"),
        },
        None if system.is_match(path) => None,
        None => done("[path removed]"),
    }
}

/// Whether `word`, which has dots in it, is a file and not a computer.
fn is_file(word: &str) -> bool {
    pattern!(r"^[\w-]+\.(?:rs|log|json|html|sock|toml|yml|yaml|service|lock|pid|js|sh|unreadable)$")
        .is_match(word)
}

/// Whether `word` is a program or a server Forager's own log names.
fn is_program(word: &str) -> bool {
    let program = [
        "org.freedesktop.",
        "org.kde.",
        "io.github.hivecommons.",
        "dev.hivecommons.forager",
    ];
    ["github.com", "api.github.com"].contains(&word)
        || program.iter().any(|name| word.starts_with(name))
}
