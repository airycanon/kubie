use std::io::{self, Stdout};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{self, disable_raw_mode, enable_raw_mode};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, HighlightSpacing, Paragraph, Row, Table, TableState};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};

use crate::settings::Fzf;

const DEFAULT_MAX_HEIGHT: u16 = 16;
const CHROME_ROWS: u16 = 3; // search bar + table header + footer

#[derive(Clone, Debug)]
pub struct SelectItem {
    pub value: String,
    pub columns: Vec<String>,
    pub active: bool,
}

pub struct SelectOptions<'a> {
    pub headers: &'a [&'a str],
    pub searchable_columns: &'a [usize],
    pub fzf: &'a Fzf,
}

struct RawModeGuard;

impl RawModeGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), crossterm::cursor::Show);
    }
}

struct Selector<'a> {
    items: Vec<SelectItem>,
    options: &'a SelectOptions<'a>,
    query: String,
    matcher: Matcher,
    matched: Vec<usize>, // item indices sorted by score
    table_state: TableState,
}

impl<'a> Selector<'a> {
    fn new(options: &'a SelectOptions<'a>, items: Vec<SelectItem>) -> Self {
        let mut s = Self {
            items,
            options,
            query: String::new(),
            matcher: Matcher::new(Config::DEFAULT),
            matched: Vec::new(),
            table_state: TableState::default(),
        };
        s.refilter();
        s
    }

    fn selected_value(&self) -> Option<String> {
        let idx = *self.matched.get(self.table_state.selected()?)?;
        Some(self.items[idx].value.clone())
    }

    fn refilter(&mut self) {
        if self.query.trim().is_empty() {
            self.matched = (0..self.items.len()).collect();
        } else {
            let case = if self.options.fzf.ignore_case {
                CaseMatching::Ignore
            } else {
                CaseMatching::Smart
            };
            let pattern = Pattern::parse(&self.query, case, Normalization::Smart);
            let mut buf = Vec::new();
            let mut scored: Vec<(usize, u32)> = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| {
                    let haystack = self
                        .options
                        .searchable_columns
                        .iter()
                        .filter_map(|&c| item.columns.get(c).map(String::as_str))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let score = pattern.score(Utf32Str::new(&haystack, &mut buf), &mut self.matcher)?;
                    Some((idx, score))
                })
                .collect();

            scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            self.matched = scored.into_iter().map(|(idx, _)| idx).collect();
        }

        self.table_state.select((!self.matched.is_empty()).then_some(0));
    }

    fn move_selection(&mut self, delta: isize) {
        if self.matched.is_empty() {
            return;
        }
        let len = self.matched.len() as isize;
        let cur = self.table_state.selected().unwrap_or(0) as isize;
        self.table_state.select(Some((cur + delta).rem_euclid(len) as usize));
    }

    /// Returns `Some(true)` to submit, `Some(false)` to cancel, `None` to keep running.
    fn handle_key(&mut self, key: KeyEvent) -> Option<bool> {
        if key.kind != KeyEventKind::Press {
            return None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        match key.code {
            KeyCode::Esc => return Some(false),
            KeyCode::Char('c') if ctrl => return Some(false),
            KeyCode::Enter if !self.matched.is_empty() => return Some(true),
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Char('p' | 'k') if ctrl => self.move_selection(-1),
            KeyCode::Char('n' | 'j') if ctrl => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-5),
            KeyCode::PageDown => self.move_selection(5),
            KeyCode::Backspace => {
                if self.query.pop().is_some() {
                    self.refilter();
                }
            }
            KeyCode::Char('u') if ctrl => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.refilter();
                }
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                self.query.push(c);
                self.refilter();
            }
            _ => {}
        }
        None
    }

    fn column_constraints(&self, has_active: bool) -> Vec<Constraint> {
        let col_count = self.options.headers.len();
        if col_count <= 1 {
            return vec![Constraint::Fill(1)];
        }
        let active_pad = if has_active { 2 } else { 0 };
        self.options
            .headers
            .iter()
            .enumerate()
            .map(|(i, header)| {
                if i + 1 == col_count {
                    return Constraint::Fill(1);
                }
                let pad = if i == 0 { active_pad } else { 0 };
                let max_w = self
                    .items
                    .iter()
                    .filter_map(|item| item.columns.get(i))
                    .map(|s| Span::raw(s.as_str()).width() + pad)
                    .fold(Span::raw(*header).width() + pad, usize::max);
                Constraint::Length(max_w as u16)
            })
            .collect()
    }

    fn render(&mut self, frame: &mut Frame) {
        let [search_area, table_area, footer_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());

        self.render_search_bar(frame, search_area);
        self.render_table(frame, table_area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                "↑/↓ move · enter select · esc cancel",
                Style::default().fg(Color::DarkGray),
            )),
            footer_area,
        );
    }

    fn render_search_bar(&self, frame: &mut Frame, area: Rect) {
        let prompt = self.options.fzf.prompt.as_deref().unwrap_or("❯ ");
        let counter = if self.options.fzf.info_hidden {
            String::new()
        } else {
            format!(" {}/{}", self.matched.len(), self.items.len())
        };

        let [input_area, count_area] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(counter.len() as u16)]).areas(area);

        let line = Line::from(vec![
            Span::styled(prompt, Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            Span::raw(&self.query),
        ]);
        frame.render_widget(Paragraph::new(line), input_area);

        if !counter.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(counter, Style::default().fg(Color::DarkGray))),
                count_area,
            );
        }

        let cursor_x =
            (input_area.x + Span::raw(prompt).width() as u16 + Span::raw(self.query.as_str()).width() as u16)
                .min(input_area.right().saturating_sub(1));
        frame.set_cursor_position((cursor_x, input_area.y));
    }

    fn render_table(&mut self, frame: &mut Frame, area: Rect) {
        let has_active = self.items.iter().any(|item| item.active);
        let constraints = self.column_constraints(has_active);
        let highlight_symbol = Span::styled("▸ ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));

        let header = Row::new(self.options.headers.iter().enumerate().map(|(i, h)| {
            if i == 0 && has_active {
                Cell::from(format!("  {h}"))
            } else {
                Cell::from(*h)
            }
        }))
        .style(Style::default().fg(Color::DarkGray).add_modifier(Modifier::BOLD));

        if self.matched.is_empty() {
            let table = Table::new(
                [Row::new([Cell::from(Span::styled(
                    "No matches",
                    Style::default().fg(Color::DarkGray),
                ))])],
                constraints,
            )
            .header(header)
            .column_spacing(2)
            .highlight_symbol(highlight_symbol)
            .highlight_spacing(HighlightSpacing::Always);
            frame.render_widget(table, area);
            return;
        }

        let selected = self.table_state.selected();
        let rows = self.matched.iter().enumerate().map(|(row_idx, &item_idx)| {
            let item = &self.items[item_idx];
            let is_selected = selected == Some(row_idx);

            let cells = item.columns.iter().enumerate().map(|(col_idx, text)| {
                let style = match (col_idx == 0, is_selected) {
                    (true, true) => Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                    (true, false) | (false, true) => Style::default(),
                    (false, false) => Style::default().fg(Color::DarkGray),
                };

                if col_idx == 0 && has_active {
                    let marker = if item.active {
                        Span::styled("● ", Style::default().fg(Color::Green))
                    } else {
                        Span::raw("  ")
                    };
                    Cell::from(Line::from(vec![marker, Span::styled(text.as_str(), style)]))
                } else {
                    Cell::from(Span::styled(text.as_str(), style))
                }
            });
            Row::new(cells)
        });

        let table = Table::new(rows, constraints)
            .header(header)
            .column_spacing(2)
            .highlight_symbol(highlight_symbol)
            .highlight_spacing(HighlightSpacing::Always);

        frame.render_stateful_widget(table, area, &mut self.table_state);
    }

    fn inline_height(fzf: &Fzf, item_count: usize, term_rows: u16) -> u16 {
        let max_rows = match fzf.height.as_deref() {
            Some(raw) => raw
                .strip_suffix('%')
                .and_then(|s| s.parse::<u16>().ok())
                .map(|pct| ((term_rows as u32 * pct.min(100) as u32) / 100) as u16)
                .or_else(|| raw.parse::<u16>().ok())
                .unwrap_or(DEFAULT_MAX_HEIGHT),
            None => DEFAULT_MAX_HEIGHT,
        };
        let desired = (item_count.max(1) as u16).saturating_add(CHROME_ROWS);
        desired.min(max_rows.max(5)).min(term_rows.saturating_sub(1).max(5))
    }
}

pub fn select(options: &SelectOptions<'_>, items: Vec<SelectItem>) -> Result<Option<String>> {
    if items.is_empty() {
        return Ok(None);
    }

    let (_, term_rows) = terminal::size().unwrap_or((80, 24));
    let height = Selector::inline_height(options.fzf, items.len(), term_rows);

    let _guard = RawModeGuard::enter()?;
    let mut terminal: Terminal<CrosstermBackend<Stdout>> = Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Inline(height),
        },
    )?;

    let mut selector = Selector::new(options, items);
    let result = loop {
        terminal.draw(|frame| selector.render(frame))?;
        if let Event::Key(key) = event::read()? {
            match selector.handle_key(key) {
                Some(true) => break selector.selected_value(),
                Some(false) => break None,
                None => {}
            }
        }
    };

    terminal.clear()?;
    execute!(io::stdout(), crossterm::cursor::MoveToColumn(0))?;
    terminal.show_cursor()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;

    use super::*;

    fn sample_items() -> Vec<SelectItem> {
        vec![
            SelectItem {
                value: "dev-local".into(),
                columns: vec!["dev-local".into(), "127.0.0.1:6443".into(), "default".into()],
                active: false,
            },
            SelectItem {
                value: "prod-cn".into(),
                columns: vec!["prod-cn".into(), "10.0.1.20:6443".into(), "payments".into()],
                active: true,
            },
            SelectItem {
                value: "staging".into(),
                columns: vec!["staging".into(), "k8s.staging.internal:6443".into(), "-".into()],
                active: false,
            },
        ]
    }

    #[test]
    fn test_fuzzy_search_and_navigation() {
        let fzf = Fzf::default();
        let options = SelectOptions {
            headers: &["CONTEXT", "SERVER", "NAMESPACE"],
            searchable_columns: &[0, 1],
            fzf: &fzf,
        };
        let mut selector = Selector::new(&options, sample_items());

        selector.move_selection(1);
        assert_eq!(selector.selected_value().as_deref(), Some("prod-cn"));
        selector.move_selection(-2);
        assert_eq!(selector.selected_value().as_deref(), Some("staging"));

        // Match by server IP
        selector.query = "10.0.1.20".into();
        selector.refilter();
        assert_eq!(selector.matched.len(), 1);
        assert_eq!(selector.selected_value().as_deref(), Some("prod-cn"));

        // Cross-column query (context + server)
        selector.query = "prod 20".into();
        selector.refilter();
        assert_eq!(selector.selected_value().as_deref(), Some("prod-cn"));

        // Non-searchable column does not match
        selector.query = "payments".into();
        selector.refilter();
        assert_eq!(selector.selected_value(), None);
    }

    #[test]
    fn test_render_table() {
        let fzf = Fzf::default();
        let options = SelectOptions {
            headers: &["CONTEXT", "SERVER", "NAMESPACE"],
            searchable_columns: &[0, 1],
            fzf: &fzf,
        };
        let mut selector = Selector::new(&options, sample_items());
        selector.move_selection(1);

        let mut terminal = Terminal::new(TestBackend::new(70, 6)).unwrap();
        terminal.draw(|frame| selector.render(frame)).unwrap();

        let rendered: String = (0..6)
            .map(|y| {
                (0..70)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("❯ "));
        assert!(rendered.contains("3/3"));
        assert!(rendered.contains("CONTEXT"));
        assert!(rendered.contains("SERVER"));
        assert!(rendered.contains("NAMESPACE"));
        assert!(rendered.contains("▸ ● prod-cn"));
        assert!(rendered.contains("10.0.1.20:6443"));
        assert!(rendered.contains("payments"));
    }
}
