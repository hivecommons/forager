//! The names a relay can be given, and why one is refused.

/// Why `name` is not a relay name, in words about the name.
pub(super) fn refused_relay_name(name: &str) -> String {
    let mut odd: Vec<char> = Vec::new();
    for c in name.trim().chars() {
        let fine = c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !fine && !odd.contains(&c) {
            odd.push(c);
        }
    }
    if odd.is_empty() {
        return format!(
            "A relay name is at most {} characters",
            crate::settings::MAX_ROLE_LENGTH
        );
    }
    let shown = odd.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(" ");
    format!(
        "A relay name can have only letters, digits, \"-\" and \"_\". It cannot have {shown}"
    )
}
