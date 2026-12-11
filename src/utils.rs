use std::cell::RefCell;
use std::path::{Path, PathBuf};

use lol_html::html_content::ContentType;
use lol_html::{EndTagHandler, HtmlRewriter, Settings, comments, doc_comments, element, text};

/// Prints to stdout with a newline, returning early with `Ok(())` if the pipe is closed.
#[macro_export]
macro_rules! safe_println {
    () => {{
        use ::std::io::Write as _;
        if let ::std::result::Result::Err(e) = ::std::writeln!(::std::io::stdout()) {
            if e.kind() == ::std::io::ErrorKind::BrokenPipe {
                return ::std::result::Result::Ok(());
            }
            return ::std::result::Result::Err(e.into());
        }
    }};
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        if let ::std::result::Result::Err(e) = ::std::writeln!(::std::io::stdout(), $($arg)*) {
            if e.kind() == ::std::io::ErrorKind::BrokenPipe {
                return ::std::result::Result::Ok(());
            }
            return ::std::result::Result::Err(e.into());
        }
    }};
}

/// Prints to stdout without a newline, returning early with `Ok(())` on broken pipe.
#[macro_export]
macro_rules! safe_print {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        if let ::std::result::Result::Err(e) = ::std::write!(::std::io::stdout(), $($arg)*) {
            if e.kind() == ::std::io::ErrorKind::BrokenPipe {
                return ::std::result::Result::Ok(());
            }
            return ::std::result::Result::Err(e.into());
        }
    }};
}

/// Writes to any destination (such as a locked `io::StdoutLock`), returning early with `Ok(())` on broken pipe.
#[macro_export]
macro_rules! safe_writeln {
    ($dst:expr) => {{
        use ::std::io::Write as _;
        if let ::std::result::Result::Err(e) = ::std::writeln!($dst) {
            if e.kind() == ::std::io::ErrorKind::BrokenPipe {
                return ::std::result::Result::Ok(());
            }
            return ::std::result::Result::Err(e.into());
        }
    }};
    ($dst:expr, $($arg:tt)*) => {{
        use ::std::io::Write as _;
        if let ::std::result::Result::Err(e) = ::std::writeln!($dst, $($arg)*) {
            if e.kind() == ::std::io::ErrorKind::BrokenPipe {
                return ::std::result::Result::Ok(());
            }
            return ::std::result::Result::Err(e.into());
        }
    }};
}

/// Converts a potentially relative path into an absolute path so `url::Url::from_file_path` succeeds.
pub fn to_absolute_path(path: &Path) -> mdx::Result<PathBuf> {
    if path.is_absolute() {
        return Ok(mdx::utils::io_utils::fix_windows_path_buf(path.to_path_buf()));
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Ok(mdx::utils::io_utils::fix_windows_path_buf(canon));
    }
    let cwd = std::env::current_dir()?;
    Ok(mdx::utils::io_utils::fix_windows_path_buf(cwd.join(path)))
}

pub fn take_chars(s: &str, n: usize) -> &str {
    let byte_end = s.char_indices().nth(n).map_or_else(|| s.len(), |(idx, _)| idx);
    &s[..byte_end]
}

/// Truncates a string containing ANSI SGR sequences to at most `max_chars` without splitting
/// an escape sequence in half, and always appends `RESET_ALL` (`\x1b[0m`).
pub fn truncate_ansi_safe(s: &str, max_chars: usize) -> String {
    let sliced = take_chars(s, max_chars);
    let safe_slice = if let Some(esc_pos) = sliced.rfind('\x1b') {
        let tail = &sliced[esc_pos..];
        // Complete CSI sequences end with an ASCII letter (like 'm')
        if !tail.chars().skip(1).any(|c| c.is_ascii_alphabetic()) {
            &sliced[..esc_pos]
        } else {
            sliced
        }
    } else {
        sliced
    };
    format!("{safe_slice}{RESET_ALL}")
}

// ANSI escape codes — basic
const BOLD_ON: &str = "\x1b[1m";
const BOLD_OFF: &str = "\x1b[22m";
const ITALIC_ON: &str = "\x1b[3m";
const ITALIC_OFF: &str = "\x1b[23m";
const UNDERLINE_ON: &str = "\x1b[4m";
const UNDERLINE_OFF: &str = "\x1b[24m";
#[allow(dead_code)]
const RED: &str = "\x1b[31m";
const LIGHT_BLUE: &str = "\x1b[94m";
const ORANGE: &str = "\x1b[38;2;255;165;0m"; // Truecolor orange
const GREEN: &str = "\x1b[32m";
const DARK_GREEN: &str = "\x1b[38;2;34;139;34m";
const BLUE: &str = "\x1b[34m";
const WHITE: &str = "\x1b[37m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const DIM: &str = "\x1b[2m";
const DIM_OFF: &str = "\x1b[22m";
const COLOR_RESET: &str = "\x1b[39m";
const RESET_ALL: &str = "\x1b[0m";

// Internal soft line-break marker: starts a new line only if not already at line start
const SOFT_NL: &str = "\x1e";
// Internal markers delimiting <h3>...</h3> so a leading duplicate headword can be stripped
const H3_START: char = '\x1d';
const H3_END: char = '\x1f';

// Indentation for se4 (definition sense) and se8 (quotation) blocks
const SE2_INDENT: &str = " ";
const SE4_INDENT: &str = "  ";
const SE6_INDENT: &str = "   ";
const SE8_INDENT: &str = "    ";

// Assumed dark terminal background for contrast calculation (roughly #1e1e1e)
const BG_LUMINANCE: f64 = 0.031;
// Minimum contrast ratio for readable text on dark background (WCAG AA for normal text = 4.5)
const MIN_CONTRAST_RATIO: f64 = 4.5;

/// Helper: push an end-tag handler onto the element.
/// Uses the `lol_html` >= 1.0 API: `el.end_tag_handlers()`.
/// Coerces the closure into `EndTagHandler<'static>` (Box<dyn `FnOnce`(...)>).
/// If the element can't have an end tag (void element), this is a no-op.
macro_rules! push_end_tag_handler {
    ($el:expr, $handler:expr) => {
        if let Some(handlers) = $el.end_tag_handlers() {
            let h: EndTagHandler = Box::new($handler);
            handlers.push(h);
        }
    };
}

/// Compute relative luminance of an sRGB color per WCAG 2.1.
/// Input: (r, g, b) as u8 values 0–255.
/// Output: luminance in range [0.0, 1.0].
fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    // Convert sRGB to linear
    fn linearize(c: u8) -> f64 {
        let s = f64::from(c) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
}

/// Compute WCAG contrast ratio between two luminances.
/// Returns value >= 1.0 (1:1 means same color, 21:1 is max).
fn contrast_ratio(l1: f64, l2: f64) -> f64 {
    let (lighter, darker) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Lighten an RGB color until it reaches the minimum contrast ratio against the dark background.
/// Returns the (possibly lightened) (r, g, b).
fn ensure_contrast(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let lum = relative_luminance(r, g, b);
    let ratio = contrast_ratio(lum, BG_LUMINANCE);
    if ratio >= MIN_CONTRAST_RATIO {
        return (r, g, b);
    }

    // Lighten by blending toward white until contrast is sufficient.
    // Binary search for the minimum blend factor.
    let mut lo: f64 = 0.0;
    let mut hi: f64 = 1.0;
    for _ in 0..20 {
        let mid = f64::midpoint(lo, hi);
        let nr = f64::from(r) + (255.0 - f64::from(r)) * mid;
        let ng = f64::from(g) + (255.0 - f64::from(g)) * mid;
        let nb = f64::from(b) + (255.0 - f64::from(b)) * mid;
        let l = relative_luminance(nr as u8, ng as u8, nb as u8);
        if contrast_ratio(l, BG_LUMINANCE) >= MIN_CONTRAST_RATIO {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let factor = hi;
    let nr = (f64::from(r) + (255.0 - f64::from(r)) * factor).min(255.0) as u8;
    let ng = (f64::from(g) + (255.0 - f64::from(g)) * factor).min(255.0) as u8;
    let nb = (f64::from(b) + (255.0 - f64::from(b)) * factor).min(255.0) as u8;
    (nr, ng, nb)
}

/// Parse a CSS/HTML color value and return an ANSI escape sequence.
/// Supports:
///   - 6-digit hex: "CA0000", "#CA0000"
///   - 3-digit hex: "#F00"
///   - CSS named colors (common subset)
///     Returns 24-bit truecolor ANSI for kitty/modern terminals.
///     Colors are checked for contrast against dark terminal background and
///     lightened if needed (WCAG AA 4.5:1 ratio).
fn color_to_ansi(color: &str) -> Option<String> {
    let color = color.trim().trim_matches('"').trim_matches('\'');
    if color.is_empty() {
        return None;
    }

    // Parse to (r, g, b) first, then contrast-check, then emit ANSI
    let (r, g, b) = parse_color_to_rgb(color)?;
    let (r, g, b) = ensure_contrast(r, g, b);
    Some(format!("\x1b[38;2;{r};{g};{b}m"))
}

/// Parse a CSS color name or hex value to (r, g, b).
fn parse_color_to_rgb(color: &str) -> Option<(u8, u8, u8)> {
    let lower = color.to_ascii_lowercase();
    // Named colors
    let rgb = match lower.as_str() {
        "black" => (0, 0, 0),
        "red" => (255, 0, 0),
        "green" | "lime" => (0, 128, 0),
        "yellow" => (255, 255, 0),
        "blue" => (0, 0, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "cyan" | "aqua" => (0, 255, 255),
        "white" => (255, 255, 255),
        "gray" | "grey" => (128, 128, 128),
        "lightgray" | "lightgrey" | "silver" => (192, 192, 192),
        "darkred" | "maroon" => (128, 0, 0),
        "darkgreen" => (0, 100, 0),
        "darkblue" | "navy" => (0, 0, 128),
        "darkcyan" | "teal" => (0, 128, 128),
        "darkmagenta" | "purple" => (128, 0, 128),
        "darkorange" => (255, 140, 0),
        "darkslategray" | "darkslategrey" => (47, 79, 79),
        "slategray" | "slategrey" => (112, 128, 144),
        "dimgray" | "dimgrey" => (105, 105, 105),
        "olive" => (128, 128, 0),
        "olivedrab" => (107, 142, 35),
        "brown" | "saddlebrown" => (139, 69, 19),
        "sienna" => (160, 82, 45),
        "chocolate" => (210, 105, 30),
        "firebrick" => (178, 34, 34),
        "crimson" => (220, 20, 60),
        "indianred" => (205, 92, 92),
        "tomato" => (255, 99, 71),
        "orangered" => (255, 69, 0),
        "coral" => (255, 127, 80),
        "salmon" => (250, 128, 114),
        "gold" => (255, 215, 0),
        "khaki" => (240, 230, 140),
        "limegreen" => (50, 205, 50),
        "forestgreen" => (34, 139, 34),
        "seagreen" => (46, 139, 87),
        "steelblue" => (70, 130, 180),
        "royalblue" => (65, 105, 225),
        "dodgerblue" => (30, 144, 255),
        "cornflowerblue" => (100, 149, 237),
        "cadetblue" => (95, 158, 160),
        "deepskyblue" => (0, 191, 255),
        "mediumblue" => (0, 0, 205),
        "midnightblue" => (25, 25, 112),
        "blueviolet" => (138, 43, 226),
        "darkviolet" => (148, 0, 211),
        "darkorchid" => (153, 50, 204),
        "mediumorchid" => (186, 85, 211),
        "orchid" => (218, 112, 214),
        "violet" => (238, 130, 238),
        "plum" => (221, 160, 221),
        "hotpink" => (255, 105, 180),
        "deeppink" => (255, 20, 147),
        "pink" => (255, 192, 203),
        "rosybrown" => (188, 143, 143),
        "tan" => (210, 180, 140),
        "peru" => (205, 133, 63),
        "burlywood" => (222, 184, 135),
        "wheat" => (245, 222, 179),
        _ => {
            // Try hex (ensure ASCII before byte slicing to avoid UTF-8 boundary panics)
            let hex = lower.strip_prefix('#').unwrap_or(&lower);
            if !hex.is_ascii() {
                return None;
            }
            return match hex.len() {
                6 => {
                    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                    Some((r, g, b))
                }
                3 => {
                    let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                    let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                    let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                    Some((r, g, b))
                }
                _ => None,
            };
        }
    };
    Some(rgb)
}

/// Strips ANSI CSI sequences and collapses whitespace into single lowercased spaces for comparison.
fn normalize_heading_text(s: &str) -> String {
    let mut plain = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while let Some(&ch) = chars.get(i) {
        if ch == '\x1b' && matches!(chars.get(i + 1), Some('[')) {
            i += 2;
            while let Some(&c) = chars.get(i) {
                i += 1;
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        if ch != H3_START && ch != H3_END {
            plain.push(ch);
        }
        i += 1;
    }
    plain.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Removes a leading `<h3>...</h3>` line when its decoded visible text matches `entry_title`,
/// and strips internal `H3_START` / `H3_END` markers from all remaining `<h3>` headings.
fn strip_leading_duplicate_h3(s: &str, entry_title: Option<&str>) -> String {
    let norm_title = entry_title.map_or_else(String::new, normalize_heading_text);
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut saw_visible_before = false;
    let mut stripped_once = false;
    let mut i = 0;

    while let Some(&ch) = chars.get(i) {
        if ch == H3_START {
            let mut end_idx = None;
            let mut j = i + 1;
            while let Some(&cj) = chars.get(j) {
                if cj == H3_END {
                    end_idx = Some(j);
                    break;
                }
                j += 1;
            }

            if let Some(end_pos) = end_idx {
                let inner: String = chars
                    .get(i + 1..end_pos)
                    .map_or_else(String::new, |slice| slice.iter().collect());
                let norm_inner = normalize_heading_text(&inner);
                if !stripped_once
                    && !saw_visible_before
                    && !norm_title.is_empty()
                    && norm_inner == norm_title
                {
                    stripped_once = true;
                    i = end_pos + 1;
                    while matches!(chars.get(i), Some('\n' | '\r' | ' ' | '\t')) {
                        i += 1;
                    }
                    continue;
                }

                if !norm_inner.is_empty() {
                    saw_visible_before = true;
                }
                out.push_str(&inner);
                i = end_pos + 1;
                continue;
            }
            i += 1;
            continue;
        }

        if ch == H3_END {
            i += 1;
            continue;
        }

        if ch == '\x1b' && matches!(chars.get(i + 1), Some('[')) {
            out.push(ch);
            out.push('[');
            i += 2;
            while let Some(&c) = chars.get(i) {
                out.push(c);
                i += 1;
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }

        if !ch.is_whitespace() {
            saw_visible_before = true;
        }
        out.push(ch);
        i += 1;
    }

    out
}

/// Extract a CSS property value from an inline style string.
/// e.g. extract_style_property("font-size:90%;color:#111111;", "color") → Some("#111111")
fn extract_style_property<'a>(style: &'a str, property: &str) -> Option<&'a str> {
    for part in style.split(';') {
        let part = part.trim();
        if let Some((_key, value)) = part.split_once(':') {
            let key = _key.trim();
            if key.eq_ignore_ascii_case(property) {
                return Some(value.trim());
            }
        }
    }
    None
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Percent-decode a URL/href segment (e.g. `peace%20of%20mind` -> `peace of mind`)
/// and strip C0/C1 control characters so href targets cannot inject terminal escapes.
fn clean_entry_target(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%'
            && let Some(&h) = bytes.get(i + 1)
            && let Some(&l) = bytes.get(i + 2)
            && let (Some(hi), Some(lo)) = (hex_val(h), hex_val(l))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8_lossy(&out)
        .chars()
        .filter(|&c| {
            let cp = c as u32;
            !(cp < 0x20 || cp == 0x7F || (0x80..=0x9F).contains(&cp))
        })
        .collect()
}

struct ListState {
    next_num: Option<usize>,
    item_indent: usize,
}

/// Renders MDX dictionary HTML to terminal with ANSI colors, bold, italic.
///
/// Works with any dictionary format — handles both standard HTML tags and
/// dictionary-specific custom tags (OED4, Webster, Collins, etc.) without configuration.
pub fn render_html_to_terminal(html: &str) -> String {
    render_html_with_title(html, None)
}

/// Renders MDX dictionary HTML to terminal, hiding a leading `<h3>` when it duplicates `entry_title`.
pub fn render_html_with_title(html: &str, entry_title: Option<&str>) -> String {
    // 1. Pre-sanitize: Remove literal terminal escapes, internal sentinels, and invalid void closing tag `</img>`
    // Keep valid closing tags (`</font>`, `</i>`, `</div>`) intact so end-tag handlers fire!
    let safe_html =
        html.replace(['\x1b', '\u{9B}', '\x1d', '\x1e', '\x1f'], "").replace("</img>", "");

    // Collect raw bytes in the rewriter sink so multi-byte UTF-8 sequences split across chunks aren't dropped
    let raw_bytes = RefCell::new(Vec::<u8>::with_capacity(safe_html.len()));
    let indent_level: RefCell<u8> = RefCell::new(0);
    let sensecat_depth = std::rc::Rc::new(std::cell::RefCell::new(0));
    let list_stack = std::rc::Rc::new(std::cell::RefCell::new(Vec::<ListState>::new()));
    let orphan_li_indent = std::rc::Rc::new(std::cell::RefCell::new(0usize));
    let active_links = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, String)>::new()));

    fn indent_str(level: u8) -> &'static str {
        match level {
            8 => SE8_INDENT,
            6 => SE6_INDENT,
            4 => SE4_INDENT,
            2 => SE2_INDENT,
            _ => "",
        }
    }

    let element_content_handlers = vec![
        // === Strip HTML comments inside any element ===
        comments!("*", {
            move |c| {
                c.remove();
                Ok(())
            }
        }),
        // === Document wrapper tags ===
        element!("html, head, body", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("title", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        text!("title", {
            move |t| {
                t.remove();
                Ok(())
            }
        }),
        // === Headers: h1, h2 ===
        element!("h1, h2", {
            move |el| {
                el.before(&format!("{SOFT_NL}{BOLD_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Header: h3 (marked so a leading headword duplicate can be hidden) ===
        element!("h3", {
            move |el| {
                el.before(&format!("{SOFT_NL}{H3_START}{BOLD_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{BOLD_OFF}{H3_END}\n"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Subheaders: h4, h5, h6 (part-of-speech / section headings) ===
        element!("h4, h5, h6", {
            move |el| {
                el.before(&format!("{SOFT_NL}{BOLD_ON}{ORANGE}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Sense Numbers: <sense-num> or class="sensenum" ===
        element!("sense-num, .sensenum", {
            move |el| {
                // Added \n here to force a linefeed before the number
                el.before(&format!("\n{BOLD_ON}{WHITE}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("pron", {
            move |el| {
                el.before(&format!("{BOLD_ON}{WHITE}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!(".pron", {
            move |el| {
                el.before(GREEN, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: <qz> Regional/grammar notes (Italic) ===
        element!("qz", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: <z> Collocation item (Newline + 2 spaces) ===
        element!("z", {
            move |el| {
                el.before("\n  ", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: <rq> Example sentence (Newline + 4 spaces + Light Blue + Italic) ===
        element!("rq", {
            move |el| {
                // Inject 4 spaces, then turn on Light Blue and Italics
                el.before(&format!("\n    {LIGHT_BLUE}{ITALIC_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    // Turn off Italics and reset color
                    end.before(&format!("{ITALIC_OFF}{COLOR_RESET}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: <vtc> Category Header (Newline + Bold Orange) ===
        element!("vtc", {
            move |el| {
                el.before(&format!("\n{BOLD_ON}{ORANGE}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: Headword ===
        element!("wh", {
            move |el| {
                el.before(BOLD_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: Primary Part of Speech ===
        element!("ue", {
            move |el| {
                // Add a space before to prevent "boatnoun"
                el.before(&format!(" {ITALIC_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: Section Part of Speech ===
        element!("uey", {
            move |el| {
                // Force onto a new line
                el.before(&format!("\n{ITALIC_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: Category Menu (e.g. ADJECTIVE | VERB) ===
        element!("vto", {
            move |el| {
                // Force the menu onto a new line
                el.before("\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Oxford Collocations: Clean up remaining silent structural tags ===
        element!("uh, vt, qkz, co, sa, sac", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === <block-title>: Bold Blue ===
        element!("block-title", {
            move |el| {
                el.before(&format!("{BOLD_ON}{BLUE}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === <lb> Label: Italic ===
        element!("lb", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Remove duplicate/noisy elements entirely ===
        element!(".hyphenation.frequent, .popetymology, .popverbs, .popcolloheader", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        // === Longman: Popup buttons (Etymology, Verb Table, Collocations) ===
        element!(".popup-button", {
            move |el| {
                // Start each section on a fresh line
                el.before("\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Etymology Formatting ===
        element!(".at-link .hyphenation", {
            move |el| {
                el.before(" ", ContentType::Text); // Add space before "render"
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!(".etymology", {
            move |el| {
                // Inject comma, space, and Yellow ANSI code
                el.before(&format!(", {YELLOW}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Verb Table Formatting ===
        element!(".lemma", {
            move |el| {
                el.before(" ", ContentType::Text); // Space before "render"
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!(".verbtable", {
            move |el| {
                push_end_tag_handler!(el, |end| {
                    // Print ": not shown" exactly ONCE at the end of the line
                    end.before(": not shown", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Etymology Date (Yellow) ===
        element!(".etymdate", {
            move |el| {
                el.before(YELLOW, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Etymology Origin (Italic) ===
        element!(".etymorigin", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Verb Tables (Hide entire table and all inner elements/text) ===
        element!("table, table *", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        text!("table, table *", {
            move |t| {
                t.remove();
                Ok(())
            }
        }),
        // === Longman: Sense Spacing Fixes ===
        element!(".signpost", {
            move |el| {
                // Add a space before and after the ALL CAPS signpost
                // so it doesn't fuse with the number or definition
                el.before(" ", ContentType::Text);
                push_end_tag_handler!(el, |end| {
                    end.before(" ", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Force newline before .sense tags (like "1 CAUSE TO BECOME") ===
        element!("span.sense.newline", {
            move |el| {
                el.before("\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman: Force newline after registerlab (e.g. "formal") ===
        element!(".registerlab", {
            move |el| {
                push_end_tag_handler!(el, |end| {
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Longman cleanup: Remove buttons/scripts leaking text ===
        element!(".tail, .colloheader", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Subscript: <sub> -> Bold ===
        element!("sub", {
            move |el| {
                el.before(BOLD_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Clean up structural tags (remove tags, keep text content) ===
        element!("subentry, exmplgrp, exmplunit, exmpl-start, exmpl", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("prongrp, pronunit, container, etym, subentryblk, inflgrp, influnit, infl", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <xrhw> cross-reference headword: green
        element!("xrhw", {
            move |el| {
                el.before(GREEN, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <var> variant: cyan
        element!("var", {
            move |el| {
                el.before(CYAN, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <vargrp> variant group: newline before, keep content
        element!("vargrp", {
            move |el| {
                el.before("\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Passthrough structural tags (remove tags, keep content) ===
        element!("xrefgrp, groupintro, xrefunit, xref, varunit", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Dictionary Sense: <sense> ===
        element!("sense", {
            move |el| {
                el.before(&format!("{BOLD_ON}{YELLOW}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Word Detail Class: .wordDetail ===
        element!(".wordDetail", {
            move |el| {
                el.before(DIM, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(DIM_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Strip <script> and all content inside ===
        element!("script", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        text!("script", {
            move |t| {
                t.remove();
                Ok(())
            }
        }),
        // === Strip <style> and all content inside ===
        element!("style", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        text!("style", {
            move |t| {
                t.remove();
                Ok(())
            }
        }),
        // === Strip <link>, <img>, <meta> (void elements, no content) ===
        element!("link", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        element!("img", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        element!("meta", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        element!("wbr", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        // === <hr> → horizontal rule ===
        element!("hr", {
            move |el| {
                el.replace(&format!("\n{}", "─".repeat(40)), ContentType::Text);
                Ok(())
            }
        }),
        // === <font> tag: handle color and size attributes ===
        element!("font", {
            move |el| {
                let mut did_color = false;

                if let Some(color_val) = el.get_attribute("color")
                    && let Some(ansi) = color_to_ansi(&color_val)
                {
                    el.before(&ansi, ContentType::Html);
                    did_color = true;
                }

                if let Some(size_val) = el.get_attribute("size") {
                    let size_str = size_val.trim();
                    let is_large =
                        size_str.starts_with('+') || size_str.parse::<i32>().is_ok_and(|n| n > 3);
                    if is_large {
                        el.before(BOLD_ON, ContentType::Html);
                        let needs_color_reset = did_color;
                        push_end_tag_handler!(el, move |end| {
                            let mut reset = BOLD_OFF.to_string();
                            if needs_color_reset {
                                reset.push_str(COLOR_RESET);
                            }
                            end.before(&reset, ContentType::Html);
                            end.remove();
                            Ok(())
                        });
                        el.remove_and_keep_content();
                        return Ok(());
                    }
                }

                if did_color {
                    push_end_tag_handler!(el, |end| {
                        end.before(COLOR_RESET, ContentType::Html);
                        end.remove();
                        Ok(())
                    });
                }

                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === <span> tag: parse inline style for color ===
        element!("span", {
            move |el| {
                let mut did_color = false;

                if let Some(style) = el.get_attribute("style")
                    && let Some(color_val) = extract_style_property(&style, "color")
                    && let Some(ansi) = color_to_ansi(color_val)
                {
                    el.before(&ansi, ContentType::Html);
                    did_color = true;
                }

                if did_color {
                    push_end_tag_handler!(el, |end| {
                        end.before(COLOR_RESET, ContentType::Html);
                        end.remove();
                        Ok(())
                    });
                }

                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Structural OED4 tags ===
        element!("se0", {
            let indent = &indent_level;
            move |el| {
                *indent.borrow_mut() = 0;
                el.before("\n\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("se2", {
            let indent = &indent_level;
            move |el| {
                *indent.borrow_mut() = 2;
                el.before(&format!("\n{SE2_INDENT}"), ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("se4", {
            let indent = &indent_level;
            move |el| {
                *indent.borrow_mut() = 4;
                el.before(&format!("\n{SE4_INDENT}"), ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("se6", {
            let indent = &indent_level;
            move |el| {
                *indent.borrow_mut() = 6;
                el.before(&format!("\n{SE6_INDENT}"), ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("se8", {
            let indent = &indent_level;
            move |el| {
                *indent.borrow_mut() = 8;
                el.before(&format!("\n{SE8_INDENT}"), ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("q", {
            let indent = &indent_level;
            move |el| {
                let level = *indent.borrow();
                el.before(&format!("\n{}", indent_str(level)), ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("seg", {
            move |el| {
                el.replace("\n───\n", ContentType::Text);
                Ok(())
            }
        }),
        element!("spg", {
            move |el| {
                el.before(&format!("\n{DIM}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(DIM_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("dg", {
            move |el| {
                el.before("\n", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === OED4 inline formatting ===

        // <hw> headword: bold + underline
        element!("hw", {
            move |el| {
                el.before(&format!("{BOLD_ON}{UNDERLINE_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{UNDERLINE_OFF}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <ph> phonetic: green
        element!("ph", {
            move |el| {
                el.before(GREEN, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <d> date: yellow, space after
        element!("d", {
            move |el| {
                el.before(YELLOW, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET} "), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <ch> citation author: bold
        element!("ch", {
            move |el| {
                el.before(BOLD_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <qt> quotation text: italic
        element!("qt", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <ls> sense label: bold
        element!("ls", {
            move |el| {
                el.before(BOLD_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <w> abbreviation: dim
        element!("w", {
            move |el| {
                el.before(DIM, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(DIM_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Collins dictionary: <def> definition → content kept, <posp> part of speech → italic ===
        element!("def", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("posp", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Collins: strip entry-index (navigation links, not content) ===
        element!("entry-index", {
            move |el| {
                el.remove();
                Ok(())
            }
        }),
        text!("entry-index", {
            move |t| {
                t.remove();
                Ok(())
            }
        }),
        // === <a> links ===
        element!("a", {
            let links = std::rc::Rc::clone(&active_links);
            move |el| {
                let href = el.get_attribute("href").unwrap_or_default();
                if let Some(stripped) = href.strip_prefix("entry://") {
                    let target = clean_entry_target(stripped);
                    el.before(&format!("{CYAN}{UNDERLINE_ON}"), ContentType::Html);
                    links.borrow_mut().push((target, String::new()));

                    let links_end = std::rc::Rc::clone(&links);
                    push_end_tag_handler!(el, move |end| {
                        let popped = links_end.borrow_mut().pop();
                        if let Some((target, raw_text)) = popped {
                            let decoded_text = html_escape::decode_html_entities(&raw_text);
                            let norm_text =
                                decoded_text.split_whitespace().collect::<Vec<_>>().join(" ");
                            let norm_target =
                                target.split_whitespace().collect::<Vec<_>>().join(" ");
                            // Only show [→target] for actual dictionary entry links when the target
                            // differs from the visible link text, and not for meta/guide '#' links.
                            let show_target = !target.contains('#')
                                && !norm_target.is_empty()
                                && !norm_text.eq_ignore_ascii_case(&norm_target);
                            if show_target {
                                end.before(
                                    &format!(
                                        "{UNDERLINE_OFF}{DIM} [→{target}]{DIM_OFF}{COLOR_RESET}"
                                    ),
                                    ContentType::Html,
                                );
                            } else {
                                end.before(
                                    &format!("{UNDERLINE_OFF}{COLOR_RESET}"),
                                    ContentType::Html,
                                );
                            }
                        } else {
                            end.before(&format!("{UNDERLINE_OFF}{COLOR_RESET}"), ContentType::Html);
                        }
                        end.remove();
                        Ok(())
                    });
                } else if !href.is_empty() {
                    el.before(&format!("{CYAN}{UNDERLINE_ON}"), ContentType::Html);
                    push_end_tag_handler!(el, |end| {
                        end.before(&format!("{UNDERLINE_OFF}{COLOR_RESET}"), ContentType::Html);
                        end.remove();
                        Ok(())
                    });
                }
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        text!("a, a *", {
            let links = std::rc::Rc::clone(&active_links);
            move |t| {
                if let Some((_, buf)) = links.borrow_mut().last_mut() {
                    buf.push_str(t.as_str());
                }
                Ok(())
            }
        }),
        // === Standard HTML formatting ===
        element!("b, strong", {
            move |el| {
                el.before(BOLD_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(BOLD_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("i, em, dfn, cite", {
            move |el| {
                el.before(ITALIC_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(ITALIC_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("u, ins", {
            move |el| {
                el.before(UNDERLINE_ON, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(UNDERLINE_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("s, strike, del", {
            move |el| {
                el.before(DIM, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(DIM_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("code, kbd, samp, tt", {
            move |el| {
                el.before(CYAN, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(COLOR_RESET, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("mark", {
            move |el| {
                el.before(&format!("{BOLD_ON}{YELLOW}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{COLOR_RESET}{BOLD_OFF}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("pre", {
            move |el| {
                el.before(SOFT_NL, ContentType::Text);
                push_end_tag_handler!(el, |end| {
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("dl", {
            move |el| {
                el.before(SOFT_NL, ContentType::Text);
                push_end_tag_handler!(el, |end| {
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("dt, summary", {
            move |el| {
                el.before(&format!("{SOFT_NL}{BOLD_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{BOLD_OFF}\n"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("dd", {
            move |el| {
                el.before(&format!("{SOFT_NL}  "), ContentType::Text);
                push_end_tag_handler!(el, |end| {
                    end.before(SOFT_NL, ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("abbr, acronym, bdi, bdo, ruby, rb, rt, rp, data, time", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("br", {
            let stack = std::rc::Rc::clone(&list_stack);
            let orphan_indent = std::rc::Rc::clone(&orphan_li_indent);
            let indent = &indent_level;
            move |el| {
                let li_pad = stack
                    .borrow()
                    .last()
                    .map_or_else(|| *orphan_indent.borrow(), |s| s.item_indent);
                if li_pad > 0 {
                    el.replace(&format!("\n{}", " ".repeat(li_pad)), ContentType::Text);
                } else {
                    let level = *indent.borrow();
                    el.replace(&format!("\n{}", indent_str(level)), ContentType::Text);
                }
                Ok(())
            }
        }),
        // === Paragraphs & Block Elements (excluding `tr` inside removed tables) ===
        element!(
            "p, div, section, article, header, footer, main, aside, nav, figure, figcaption, details, hgroup, address",
            {
                let indent = &indent_level;
                move |el| {
                    // Skip adding block newlines for Longman inline-wrapper divs
                    if let Some(class) = el.get_attribute("class")
                        && (class.contains("lemma")
                            || class.contains("etymology")
                            || class.contains("verbtable")
                            || class.contains("at-link")
                            || class.contains("content"))
                    {
                        el.remove_and_keep_content();
                        return Ok(());
                    }

                    if el
                        .get_attribute("style")
                        .and_then(|s| {
                            extract_style_property(&s, "display").map(str::to_ascii_lowercase)
                        })
                        .is_some_and(|d| d.starts_with("inline"))
                    {
                        el.remove_and_keep_content();
                        return Ok(());
                    }

                    el.before(SOFT_NL, ContentType::Text);

                    let indent2 = indent.clone();
                    push_end_tag_handler!(el, move |end| {
                        let level = *indent2.borrow();
                        end.before(&format!("\n{}", indent_str(level)), ContentType::Text);
                        end.remove();
                        Ok(())
                    });
                    el.remove_and_keep_content();
                    Ok(())
                }
            }
        ),
        // === Blockquote: block-level quote, rendered in light blue ===
        element!("blockquote", {
            let indent = &indent_level;
            move |el| {
                let level = *indent.borrow();
                // Start on a new line at the current indent, then turn on light blue
                el.before(&format!("\n{}{LIGHT_BLUE}", indent_str(level)), ContentType::Html);

                let indent2 = indent.clone();
                push_end_tag_handler!(el, move |end| {
                    let level = *indent2.borrow();
                    // Reset color and break to a new line at the current indent
                    end.before(&format!("{COLOR_RESET}\n{}", indent_str(level)), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Ordered Lists: <ol> ===
        element!("ol", {
            let stack = std::rc::Rc::clone(&list_stack);
            move |el| {
                let start = el
                    .get_attribute("start")
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .unwrap_or(1);
                stack.borrow_mut().push(ListState { next_num: Some(start), item_indent: 0 });
                el.before(SOFT_NL, ContentType::Text);

                let stack_end = std::rc::Rc::clone(&stack);
                push_end_tag_handler!(el, move |end| {
                    let mut b_stack = stack_end.borrow_mut();
                    b_stack.pop();
                    // Add a newline when a top-level list closes to separate following sections
                    if b_stack.is_empty() {
                        end.before("\n", ContentType::Text);
                    } else {
                        end.before(SOFT_NL, ContentType::Text);
                    }
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Unordered Lists: <ul> ===
        element!("ul", {
            let stack = std::rc::Rc::clone(&list_stack);
            move |el| {
                stack.borrow_mut().push(ListState { next_num: None, item_indent: 0 });
                el.before(SOFT_NL, ContentType::Text);

                let stack_end = std::rc::Rc::clone(&stack);
                push_end_tag_handler!(el, move |end| {
                    let mut b_stack = stack_end.borrow_mut();
                    b_stack.pop();
                    // Add a newline when a top-level list closes
                    if b_stack.is_empty() {
                        end.before("\n", ContentType::Text);
                    } else {
                        end.before(SOFT_NL, ContentType::Text);
                    }
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === List Items: <li> ===
        element!("li", {
            let stack = std::rc::Rc::clone(&list_stack);
            let orphan_indent = std::rc::Rc::clone(&orphan_li_indent);
            move |el| {
                let mut b_stack = stack.borrow_mut();
                let depth = b_stack.len();
                // If we are inside an <ol>, get the number and increment it.
                // If we are inside a <ul> (or missing <ol>), fallback to a bullet point.
                let prefix = if let Some(state) = b_stack.last_mut() {
                    let indent = "  ".repeat(depth);
                    if let Some(ref mut n) = state.next_num {
                        let cur = *n;
                        *n += 1;
                        let digits = cur.to_string().len();
                        state.item_indent = indent.len() + digits + 2;
                        format!("{SOFT_NL}{indent}{BOLD_ON}{YELLOW}{cur}.{COLOR_RESET}{BOLD_OFF} ")
                    } else {
                        state.item_indent = indent.len() + 2;
                        format!("{SOFT_NL}{indent}{DIM}•{DIM_OFF} ")
                    }
                } else {
                    *orphan_indent.borrow_mut() = 2;
                    format!("{SOFT_NL}{DIM}•{DIM_OFF} ")
                };
                drop(b_stack);

                el.before(&prefix, ContentType::Html);

                let stack_end = std::rc::Rc::clone(&stack);
                let orphan_end = std::rc::Rc::clone(&orphan_indent);
                push_end_tag_handler!(el, move |end| {
                    if let Some(state) = stack_end.borrow_mut().last_mut() {
                        state.item_indent = 0;
                    } else {
                        *orphan_end.borrow_mut() = 0;
                    }
                    end.before(SOFT_NL, ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Part of Speech: <pos> tag or class="pos" ===
        element!("pos, .pos", {
            move |el| {
                // Prepending a space fixes the missing gap after the pronunciation
                el.before(&format!(" {DARK_GREEN}{ITALIC_ON}"), ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(&format!("{ITALIC_OFF}{COLOR_RESET}"), ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Chambers structural tags ===
        element!("cb13, cb13_entry, m_entry, mwe", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("sup", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("small", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <st> struck-through text in OED → dim
        element!("st", {
            move |el| {
                el.before(DIM, ContentType::Html);
                push_end_tag_handler!(el, |end| {
                    end.before(DIM_OFF, ContentType::Html);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Passthrough structural wrappers: remove tag, keep content ===
        element!("phon, gbl, gbr, n, c, cw, hg, idg, see, cnt, com, trn", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // Collins dictionary structural tags — with spacing
        element!("superentry, entry, hwgrp, hwunit, datablk", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // <hwblk> headword block: add newline after to separate from definition
        element!("hwblk", {
            move |el| {
                push_end_tag_handler!(el, |end| {
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Etymonline: Related Headword (<a class="related_hw">): newline after to separate from definition ===
        element!(".related_hw", {
            move |el| {
                push_end_tag_handler!(el, |end| {
                    end.before("\n", ContentType::Text);
                    end.remove();
                    Ok(())
                });
                Ok(())
            }
        }),
        // <gramcat> grammar category: add space before for separation
        element!("gramcat", {
            move |el| {
                el.before(" ", ContentType::Text);
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // === Sense Categories: track nesting for indentation ===
        element!("sensecat", {
            let depth = std::rc::Rc::clone(&sensecat_depth);
            move |el| {
                // Indent 4 spaces per depth level (0 spaces for main senses, 4 for sub-senses)
                let indent_str = "    ".repeat(*depth.borrow());
                el.before(&format!("\n{indent_str}"), ContentType::Text);

                // Increase depth for any tags nested inside this one
                *depth.borrow_mut() += 1;

                let depth_end = std::rc::Rc::clone(&depth);
                push_end_tag_handler!(el, move |end| {
                    // Decrease depth when we exit the tag
                    *depth_end.borrow_mut() -= 1;
                    end.remove();
                    Ok(())
                });

                el.remove_and_keep_content();
                Ok(())
            }
        }),
        element!("pospgrp, pospunit, defgrp, defunit", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
        // The OED4 root element
        element!("oed4", {
            move |el| {
                el.remove_and_keep_content();
                Ok(())
            }
        }),
    ];

    let document_content_handlers = vec![
        // === Strip HTML comments at document level (not inside any element) ===
        doc_comments!(|c| {
            c.remove();
            Ok(())
        }),
    ];

    let mut settings = Settings::new();

    // Append each element handler using the v3 builder API
    for handler in element_content_handlers {
        settings = settings.append_element_content_handler(handler);
    }

    // Append the document handlers
    for handler in document_content_handlers {
        settings = settings.append_document_content_handler(handler);
    }

    let mut rewriter = HtmlRewriter::new(settings, |chunk: &[u8]| {
        raw_bytes.borrow_mut().extend_from_slice(chunk);
    });

    if let Err(e) = rewriter.write(safe_html.as_bytes()) {
        eprintln!("HTML render error: {e}");
    }
    if let Err(e) = rewriter.end() {
        eprintln!("HTML render end error: {e}");
    }

    let raw = String::from_utf8_lossy(&raw_bytes.into_inner()).into_owned();

    // Post-process:
    // 1. Decode HTML entities safely (up to 40 chars lookahead for long HTML5 named entities)
    // 2. Strip OED source formatting: \n followed by \t (inter-tag whitespace)
    // 3. Resolve soft line breaks (\x1e) and condense 3+ consecutive newlines into 2 in O(N) linear time,
    //    treating handler-emitted ANSI SGR sequences as zero-width.
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();

    let mut cleaned = String::with_capacity(raw.len());
    let mut newline_count = 0u32;
    let mut at_doc_start = true;
    let mut i = 0;
    while i < len {
        let Some(&ch) = chars.get(i) else {
            break;
        };
        match ch {
            '\x1b' => {
                cleaned.push(ch);
                i += 1;
                if matches!(chars.get(i), Some('[')) {
                    cleaned.push('[');
                    i += 1;
                    while let Some(&c) = chars.get(i) {
                        cleaned.push(c);
                        i += 1;
                        if c.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\x1e' => {
                if !at_doc_start && newline_count == 0 {
                    cleaned.push('\n');
                    newline_count = 1;
                }
                i += 1;
            }
            '&' => {
                let mut j = i + 1;
                let mut found_semi = false;
                // Lookahead up to 40 chars to cover all standard HTML5 named entities
                while j - i < 40 {
                    let Some(&cj) = chars.get(j) else {
                        break;
                    };
                    if cj == ';' {
                        found_semi = true;
                        break;
                    }
                    if cj.is_whitespace() || cj == '&' {
                        break; // Invalid entity structure
                    }
                    j += 1;
                }

                if found_semi {
                    let entity: String =
                        chars.get(i..=j).map_or_else(String::new, |s| s.iter().collect());
                    let decoded = html_escape::decode_html_entities(&entity);

                    // SECURE FILTER: block C0 controls (< 0x20 except tab/nl/cr), DEL (0x7F),
                    // and C1 controls (0x80-0x9F, which includes 8-bit terminal escapes).
                    let has_control = decoded.chars().any(|c| {
                        let cp = c as u32;
                        (cp < 0x20 && cp != 0x09 && cp != 0x0A && cp != 0x0D)
                            || cp == 0x7F
                            || (0x80..=0x9F).contains(&cp)
                    });

                    if has_control {
                        // Malicious entity detected (e.g., &#x1B;): delete it by skipping it
                        i = j + 1;
                        continue;
                    }
                    // Safe entity: push characters to output
                    for mut dc in decoded.chars() {
                        if dc == '\r' {
                            continue;
                        }
                        if dc == '\n' {
                            if !at_doc_start {
                                newline_count += 1;
                                if newline_count <= 2 {
                                    cleaned.push('\n');
                                }
                            }
                            continue;
                        }
                        // Translate non-breaking spaces to standard spaces
                        if dc == '\u{A0}' {
                            dc = ' ';
                        }
                        at_doc_start = false;
                        cleaned.push(dc);
                        newline_count = 0;
                    }
                    i = j + 1;
                    continue;
                }
                // False alarm, just push the '&'
                at_doc_start = false;
                cleaned.push(ch);
                newline_count = 0;
                i += 1;
            }
            '\r' => {
                i += 1;
            }
            '\n' => {
                // Check if this \n is followed by \t (OED source inter-tag whitespace)
                let mut j = i + 1;
                while matches!(chars.get(j), Some('\t')) {
                    j += 1;
                }
                if j > i + 1 {
                    // \n followed by tabs → OED source formatting, skip entirely
                    i = j;
                } else if at_doc_start {
                    i += 1;
                } else {
                    newline_count += 1;
                    if newline_count <= 2 {
                        cleaned.push('\n');
                    }
                    i += 1;
                }
            }
            ' ' | '\t' => {
                // Look ahead to see if these spaces are just trailing before a newline
                let mut j = i;
                while matches!(chars.get(j), Some(' ' | '\t')) {
                    j += 1;
                }

                // Peek past any zero-width ANSI SGR sequences or h3 markers after the spaces
                let mut k = j;
                loop {
                    if matches!(chars.get(k), Some(&H3_START | &H3_END)) {
                        k += 1;
                    } else if matches!(chars.get(k), Some('\x1b'))
                        && matches!(chars.get(k + 1), Some('['))
                    {
                        k += 2;
                        while let Some(&c) = chars.get(k) {
                            k += 1;
                            if c.is_ascii_alphabetic() {
                                break;
                            }
                        }
                    } else {
                        break;
                    }
                }

                // If the spaces lead straight into a newline (or end of file),
                // skip them so they don't reset our newline_count condenser!
                if matches!(chars.get(k), None | Some('\n' | '\r' | '\x1e')) {
                    i = j;
                    continue;
                }

                // Otherwise, emit the entire run of spaces/tabs in one pass (O(N) total time)
                at_doc_start = false;
                newline_count = 0;
                if let Some(space_slice) = chars.get(i..j) {
                    cleaned.extend(space_slice.iter().copied());
                }
                i = j;
            }
            H3_START | H3_END => {
                cleaned.push(ch);
                i += 1;
            }
            _ => {
                at_doc_start = false;
                newline_count = 0;
                cleaned.push(ch);
                i += 1;
            }
        }
    }

    let deduped = strip_leading_duplicate_h3(&cleaned, entry_title);
    let trimmed = deduped.trim();
    format!("{trimmed}{RESET_ALL}")
}
