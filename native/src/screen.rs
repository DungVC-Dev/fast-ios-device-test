//! What a selector names on screen, as the Simulator engine needs it.

use serde_json::Value;

pub const SELECTOR_KEYS: [&str; 8] =
    ["label", "label_contains", "label_is_empty", "id", "value", "element_type", "enabled", "frame"];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Frame {
    pub fn mid(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

pub fn prompt_choice(title: &str, buttons: &[&str], entries: &[Value]) -> Option<String> {
    let mut owned = false;
    for rule in entries.iter().filter_map(Value::as_object) {
        let Some(fragment) = rule.get("title_contains").and_then(Value::as_str) else { continue };
        if !title.to_lowercase().contains(&fragment.to_lowercase()) {
            continue;
        }
        owned = true;
        if let Some(tap) = rule.get("tap").and_then(Value::as_str).filter(|t| buttons.contains(t)) {
            return Some(tap.to_owned());
        }
    }
    if owned {
        return None;
    }
    entries.iter().filter_map(Value::as_str).find(|l| buttons.contains(l)).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_owns_its_prompt() {
        let entries = [json!({"title_contains": "track", "tap": "Ask App Not to Track"}), json!("Allow")];
        assert_eq!(prompt_choice("Allow to TRACK?", &["Allow"], &entries), None);
        assert_eq!(prompt_choice("Photos", &["Allow", "No"], &entries), Some("Allow".into()));
    }

}
