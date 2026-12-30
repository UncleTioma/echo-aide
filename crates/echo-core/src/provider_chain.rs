//! The order the AI providers are asked in. The router and the model chip share it.

/// The primary, then the configured fallback, then the built-in model.
pub fn names<'a>(primary: &'a str, fallback: &'a str, offline_fallback: bool) -> Vec<&'a str> {
    let mut names = vec![primary];
    if offline_fallback {
        for name in [fallback, "local"] {
            // Claude Code spends the user's own subscription: only as the provider they picked.
            if !names.contains(&name) && name != "claude_code" {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fallbacks_follow_the_primary_once_each() {
        assert_eq!(names("gemini", "ollama", true), ["gemini", "ollama", "local"]);
        assert_eq!(names("gemini", "local", true), ["gemini", "local"]);
        assert_eq!(names("local", "local", true), ["local"]);
        assert_eq!(names("gemini", "ollama", false), ["gemini"]);
        assert_eq!(names("gemini", "claude_code", true), ["gemini", "local"]);
        assert_eq!(names("claude_code", "local", true), ["claude_code", "local"]);
    }
}
