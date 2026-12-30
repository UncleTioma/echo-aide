//! Command tables and Unicode math alphabets.

use super::parse::Class;
use super::parse::Class::{Bin, Close, Open, Ord, Punct, Rel};

pub(super) fn symbol(name: &str) -> Option<(char, Class)> {
    Some(match name {
        "alpha" => ('α', Ord),
        "beta" => ('β', Ord),
        "gamma" => ('γ', Ord),
        "delta" => ('δ', Ord),
        "epsilon" => ('ϵ', Ord),
        "varepsilon" => ('ε', Ord),
        "zeta" => ('ζ', Ord),
        "eta" => ('η', Ord),
        "theta" => ('θ', Ord),
        "vartheta" => ('ϑ', Ord),
        "iota" => ('ι', Ord),
        "kappa" => ('κ', Ord),
        "lambda" => ('λ', Ord),
        "mu" => ('μ', Ord),
        "nu" => ('ν', Ord),
        "xi" => ('ξ', Ord),
        "pi" => ('π', Ord),
        "varpi" => ('ϖ', Ord),
        "rho" => ('ρ', Ord),
        "varrho" => ('ϱ', Ord),
        "sigma" => ('σ', Ord),
        "varsigma" => ('ς', Ord),
        "tau" => ('τ', Ord),
        "upsilon" => ('υ', Ord),
        "phi" => ('ϕ', Ord),
        "varphi" => ('φ', Ord),
        "chi" => ('χ', Ord),
        "psi" => ('ψ', Ord),
        "omega" => ('ω', Ord),
        "Gamma" => ('Γ', Ord),
        "Delta" => ('Δ', Ord),
        "Theta" => ('Θ', Ord),
        "Lambda" => ('Λ', Ord),
        "Xi" => ('Ξ', Ord),
        "Pi" => ('Π', Ord),
        "Sigma" => ('Σ', Ord),
        "Upsilon" => ('Υ', Ord),
        "Phi" => ('Φ', Ord),
        "Psi" => ('Ψ', Ord),
        "Omega" => ('Ω', Ord),

        "pm" => ('±', Bin),
        "mp" => ('∓', Bin),
        "times" => ('×', Bin),
        "div" => ('÷', Bin),
        "cdot" => ('⋅', Bin),
        "ast" => ('∗', Bin),
        "star" => ('⋆', Bin),
        "circ" => ('∘', Bin),
        "bullet" => ('∙', Bin),
        "cup" => ('∪', Bin),
        "cap" => ('∩', Bin),
        "setminus" => ('∖', Bin),
        "oplus" => ('⊕', Bin),
        "otimes" => ('⊗', Bin),
        "wedge" | "land" => ('∧', Bin),
        "vee" | "lor" => ('∨', Bin),

        "le" | "leq" => ('≤', Rel),
        "ge" | "geq" => ('≥', Rel),
        "ne" | "neq" => ('≠', Rel),
        "approx" => ('≈', Rel),
        "equiv" => ('≡', Rel),
        "sim" => ('∼', Rel),
        "simeq" => ('≃', Rel),
        "cong" => ('≅', Rel),
        "propto" => ('∝', Rel),
        "ll" => ('≪', Rel),
        "gg" => ('≫', Rel),
        "in" => ('∈', Rel),
        "notin" => ('∉', Rel),
        "ni" => ('∋', Rel),
        "subset" => ('⊂', Rel),
        "supset" => ('⊃', Rel),
        "subseteq" => ('⊆', Rel),
        "supseteq" => ('⊇', Rel),
        "mid" => ('∣', Rel),
        "parallel" => ('∥', Rel),
        "perp" => ('⊥', Rel),
        "to" | "rightarrow" => ('→', Rel),
        "leftarrow" | "gets" => ('←', Rel),
        "leftrightarrow" => ('↔', Rel),
        "Rightarrow" => ('⇒', Rel),
        "Leftarrow" => ('⇐', Rel),
        "Leftrightarrow" => ('⇔', Rel),
        "implies" => ('⟹', Rel),
        "iff" => ('⟺', Rel),
        "mapsto" => ('↦', Rel),

        "infty" => ('∞', Ord),
        "partial" => ('∂', Ord),
        "nabla" => ('∇', Ord),
        "forall" => ('∀', Ord),
        "exists" => ('∃', Ord),
        "neg" | "lnot" => ('¬', Ord),
        "emptyset" | "varnothing" => ('∅', Ord),
        "angle" => ('∠', Ord),
        "triangle" => ('△', Ord),
        "hbar" => ('ℏ', Ord),
        "ell" => ('ℓ', Ord),
        "Re" => ('ℜ', Ord),
        "Im" => ('ℑ', Ord),
        "aleph" => ('ℵ', Ord),
        "prime" => ('′', Ord),
        "degree" => ('°', Ord),
        "therefore" => ('∴', Rel),
        "because" => ('∵', Rel),
        "ldots" | "dots" => ('…', Ord),
        "cdots" => ('⋯', Ord),
        "vdots" => ('⋮', Ord),
        "ddots" => ('⋱', Ord),

        "{" | "lbrace" => ('{', Open),
        "}" | "rbrace" => ('}', Close),
        "langle" => ('⟨', Open),
        "rangle" => ('⟩', Close),
        "lfloor" => ('⌊', Open),
        "rfloor" => ('⌋', Close),
        "lceil" => ('⌈', Open),
        "rceil" => ('⌉', Close),
        "|" | "Vert" => ('‖', Ord),
        "vert" => ('|', Ord),
        "colon" => (':', Punct),
        "%" => ('%', Ord),
        "#" => ('#', Ord),
        "&" => ('&', Ord),
        "$" => ('$', Ord),
        "_" => ('_', Ord),
        _ => return None,
    })
}

/// Large operators: glyph and whether limits go above and below in display style.
pub(super) fn big_op(name: &str) -> Option<(char, bool)> {
    Some(match name {
        "sum" => ('∑', true),
        "prod" => ('∏', true),
        "coprod" => ('∐', true),
        "bigcup" => ('⋃', true),
        "bigcap" => ('⋂', true),
        "int" => ('∫', false),
        "iint" => ('∬', false),
        "iiint" => ('∭', false),
        "oint" => ('∮', false),
        _ => return None,
    })
}

/// Upright function names; the flag marks those that take limits underneath.
pub(super) fn function(name: &str) -> Option<bool> {
    match name {
        "lim" | "max" | "min" | "sup" | "inf" | "limsup" | "liminf" | "det" | "gcd" => Some(true),
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan" | "sinh" | "cosh" | "tanh"
        | "log" | "ln" | "lg" | "exp" | "arg" | "deg" | "dim" | "ker" | "Pr" => Some(false),
        _ => None,
    }
}

fn offset(base: u32, c: char, from: char) -> char {
    char::from_u32(base + (c as u32 - from as u32)).unwrap_or(c)
}

/// Mathematical italic, as TeX sets variables. Cambria Math has real glyphs for these.
pub(super) fn italic(c: char) -> char {
    match c {
        'h' => 'ℎ',
        'A'..='Z' => offset(0x1D434, c, 'A'),
        'a'..='z' => offset(0x1D44E, c, 'a'),
        'α'..='ω' => offset(0x1D6FC, c, 'α'),
        'ϵ' => '𝜖',
        'ϑ' => '𝜗',
        'ϕ' => '𝜙',
        'ϱ' => '𝜚',
        'ϖ' => '𝜛',
        _ => c,
    }
}

pub(super) fn bold(c: char) -> char {
    match c {
        'A'..='Z' => offset(0x1D400, c, 'A'),
        'a'..='z' => offset(0x1D41A, c, 'a'),
        '0'..='9' => offset(0x1D7CE, c, '0'),
        _ => c,
    }
}

pub(super) fn double_struck(c: char) -> char {
    match c {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        'A'..='Z' => offset(0x1D538, c, 'A'),
        'a'..='z' => offset(0x1D552, c, 'a'),
        '0'..='9' => offset(0x1D7D8, c, '0'),
        _ => c,
    }
}

pub(super) fn script(c: char) -> char {
    match c {
        'B' => 'ℬ',
        'E' => 'ℰ',
        'F' => 'ℱ',
        'H' => 'ℋ',
        'I' => 'ℐ',
        'L' => 'ℒ',
        'M' => 'ℳ',
        'R' => 'ℛ',
        'A'..='Z' => offset(0x1D49C, c, 'A'),
        _ => c,
    }
}
