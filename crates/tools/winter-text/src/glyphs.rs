//! Inserting a Greek letter or a math symbol by its name, picked from a
//! list, for text that has no key for one.

use winter_model::editor::{EditorOutcome, PickPlacement, PickRequest, PromptReply};

use crate::{TextEditor, session};

// ========================================================================
// Constants
// ========================================================================

/// The tag of the list the symbol is picked from.
const ASK_SYMBOL: &str = "insert_symbol";

/// What sits between a symbol and its name in the list.
const GAP: &str = "  ";

/// Each symbol and its name, as TeX names it.
const GLYPHS: &[(char, &str)] = &[
    ('α', "alpha"),
    ('β', "beta"),
    ('γ', "gamma"),
    ('δ', "delta"),
    ('ε', "epsilon"),
    ('ζ', "zeta"),
    ('η', "eta"),
    ('θ', "theta"),
    ('ι', "iota"),
    ('κ', "kappa"),
    ('λ', "lambda"),
    ('μ', "mu"),
    ('ν', "nu"),
    ('ξ', "xi"),
    ('π', "pi"),
    ('ρ', "rho"),
    ('σ', "sigma"),
    ('τ', "tau"),
    ('υ', "upsilon"),
    ('φ', "phi"),
    ('χ', "chi"),
    ('ψ', "psi"),
    ('ω', "omega"),
    ('Γ', "Gamma"),
    ('Δ', "Delta"),
    ('Θ', "Theta"),
    ('Λ', "Lambda"),
    ('Ξ', "Xi"),
    ('Π', "Pi"),
    ('Σ', "Sigma"),
    ('Φ', "Phi"),
    ('Ψ', "Psi"),
    ('Ω', "Omega"),
    ('∀', "forall"),
    ('∃', "exists"),
    ('¬', "neg"),
    ('∧', "wedge"),
    ('∨', "vee"),
    ('∈', "in"),
    ('∉', "notin"),
    ('⊂', "subset"),
    ('⊆', "subseteq"),
    ('∪', "cup"),
    ('∩', "cap"),
    ('∅', "emptyset"),
    ('∞', "infty"),
    ('∂', "partial"),
    ('∇', "nabla"),
    ('∑', "sum"),
    ('∏', "prod"),
    ('∫', "int"),
    ('√', "sqrt"),
    ('±', "pm"),
    ('×', "times"),
    ('÷', "div"),
    ('·', "cdot"),
    ('≤', "leq"),
    ('≥', "geq"),
    ('≠', "neq"),
    ('≈', "approx"),
    ('≡', "equiv"),
    ('∝', "propto"),
    ('→', "to"),
    ('←', "leftarrow"),
    ('↔', "leftrightarrow"),
    ('⇒', "implies"),
    ('⇔', "iff"),
    ('↦', "mapsto"),
    ('ℕ', "naturals"),
    ('ℤ', "integers"),
    ('ℚ', "rationals"),
    ('ℝ', "reals"),
    ('ℂ', "complex"),
    ('°', "degree"),
];

// ========================================================================
// Functions
// ========================================================================

/// `insert_symbol`: lists the symbols to pick one to type.
pub(crate) fn ask(_: &mut TextEditor) -> EditorOutcome {
    EditorOutcome::Pick(PickRequest {
        icons: Vec::new(),
        items: GLYPHS
            .iter()
            .map(|(glyph, name)| format!("{glyph}{GAP}{name}"))
            .collect(),
        label: "Insert symbol".into(),
        placeholder: "Name".into(),
        placement: PickPlacement::Centered,
        tag: ASK_SYMBOL,
    })
}

/// Types the symbol picked at the cursor; `None` for an answer to
/// another question.
pub(crate) fn on_prompt(editor: &mut TextEditor, reply: &PromptReply) -> Option<EditorOutcome> {
    if reply.tag != ASK_SYMBOL {
        return None;
    }
    let glyph = reply
        .answer
        .as_deref()
        .and_then(|answer| answer.chars().next());
    if let Some(glyph) = glyph {
        let view = editor.view_id();
        session::with(|session| {
            let Some(cursor) = session.editor.view(view).map(cherry::View::cursor) else {
                return;
            };
            let edit = cherry::Edit::new(cursor..cursor, glyph.to_string());
            session.editor.apply_edits(view, vec![edit]);
            session.editor.set_cursor(view, cursor + 1);
        });
    }
    Some(EditorOutcome::Consumed)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn test_each_symbol_and_name_is_listed_once() {
        let glyphs: HashSet<char> = GLYPHS.iter().map(|(glyph, _)| *glyph).collect();
        let names: HashSet<&str> = GLYPHS.iter().map(|(_, name)| *name).collect();
        assert_eq!(glyphs.len(), GLYPHS.len());
        assert_eq!(names.len(), GLYPHS.len());
    }
}
