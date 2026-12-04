use egui::{Color32, FontId};

#[derive(Clone, Copy)]
struct Style {
    foreground: Color32,
    bold: bool,
    italic: bool,
    underline: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { foreground: Color32::from_rgb(212, 217, 220), bold: false, italic: false, underline: false }
    }
}

pub(crate) fn layout_lines(output: &str) -> Vec<egui::text::LayoutJob> {
    let mut state = Style::default();
    output.split_terminator('\n').map(|line| layout_line(line.trim_end_matches('\r'), &mut state)).collect()
}

pub(crate) fn plain_text(output: &str) -> String {
    let mut result = String::new();
    let mut chars = output.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for code in chars.by_ref() {
                if ('@'..='~').contains(&code) {
                    break;
                }
            }
        } else {
            result.push(character);
        }
    }
    result
}

fn layout_line(line: &str, state: &mut Style) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if character != '\u{1b}' {
            continue;
        }
        if let Some((_, '[')) = chars.peek() {
            if start < index {
                append(&mut job, &line[start..index], *state);
            }
            chars.next();
            let mut params = String::new();
            let mut end = index + 2;
            for (offset, symbol) in chars.by_ref() {
                end = offset + symbol.len_utf8();
                if symbol == 'm' {
                    apply_sgr(&params, state);
                    break;
                }
                if ('@'..='~').contains(&symbol) {
                    break;
                }
                params.push(symbol);
            }
            start = end;
        }
    }
    if start < line.len() {
        append(&mut job, &line[start..], *state);
    }
    job
}

fn append(job: &mut egui::text::LayoutJob, text: &str, style: Style) {
    let mut format = egui::TextFormat { font_id: FontId::monospace(13.0), color: style.foreground, ..Default::default() };
    if style.bold {
        format.font_id = FontId::monospace(13.6);
    }
    format.italics = style.italic;
    if style.underline {
        format.underline = egui::Stroke::new(1.0, style.foreground);
    }
    job.append(text, 0.0, format);
}

fn apply_sgr(params: &str, style: &mut Style) {
    let values: Vec<u16> = params
        .split(';')
        .map(|value| if value.is_empty() { Some(0) } else { value.parse::<u16>().ok() })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    if values.is_empty() {
        *style = Style::default();
        return;
    }
    let mut index = 0;
    while index < values.len() {
        let code = values[index];
        match code {
            0 => *style = Style::default(),
            1 => style.bold = true,
            3 => style.italic = true,
            4 => style.underline = true,
            22 => style.bold = false,
            23 => style.italic = false,
            24 => style.underline = false,
            30..=37 => style.foreground = palette((code - 30) as u8, false),
            90..=97 => style.foreground = palette((code - 90) as u8, true),
            39 => style.foreground = Style::default().foreground,
            38 if index + 4 < values.len() && values[index + 1] == 2 => {
                style.foreground =
                    Color32::from_rgb(values[index + 2].min(255) as u8, values[index + 3].min(255) as u8, values[index + 4].min(255) as u8);
                index += 4;
            }
            38 if index + 2 < values.len() && values[index + 1] == 5 => {
                style.foreground = xterm_color(values[index + 2]);
                index += 2;
            }
            _ => {}
        }
        index += 1;
    }
}

fn palette(code: u8, bright: bool) -> Color32 {
    let colors = if bright {
        [[92, 99, 112], [255, 106, 111], [104, 211, 154], [255, 211, 106], [120, 161, 255], [219, 143, 255], [90, 212, 214], [245, 246, 247]]
    } else {
        [[0, 0, 0], [190, 63, 68], [58, 159, 99], [190, 146, 55], [65, 111, 192], [149, 81, 175], [49, 151, 159], [210, 210, 210]]
    };
    let rgb = colors[usize::from(code.min(7))];
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn xterm_color(index: u16) -> Color32 {
    match index {
        0..=7 => palette(index as u8, false),
        8..=15 => palette((index - 8) as u8, true),
        16..=231 => {
            let value = index - 16;
            let convert = |part| if part == 0 { 0 } else { 55 + part * 40 };
            Color32::from_rgb(convert(value / 36) as u8, convert(value / 6 % 6) as u8, convert(value % 6) as u8)
        }
        232..=255 => {
            let value = ((index - 232) * 10 + 8) as u8;
            Color32::from_gray(value)
        }
        _ => Style::default().foreground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_ansi_and_emoji_render_without_control_characters() {
        let line = "\u{1b}[38;2;255;120;15mHello 🦋\u{1b}[0m";
        assert_eq!(plain_text(line), "Hello 🦋");
        let jobs = layout_lines(line);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].text, "Hello 🦋");
    }
}
