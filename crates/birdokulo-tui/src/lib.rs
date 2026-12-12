// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal interface of birdokulo: type an address, the results follow as you type. Keyboard and mouse – a click on
//! a result selects it, on an action does what its key does, the wheel moves like the arrow keys. It works through the
//! workspace of `birdokulo-service` only, like every other interface.

use ratatui::{
    Frame,
    crossterm::{
        event::{
            self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
            MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
    },
    layout::{Constraint, Layout, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph},
};

use birdokulo_core::Hit;
use birdokulo_service::Workspace;

/// Why the interface ended with an error.
#[derive(Debug, thiserror::Error)]
pub enum TuiError {
    /// The terminal.
    #[error("terminal: {0}")]
    Terminal(#[from] std::io::Error),
}

/// The actions at the bottom: what they do and their key – clickable as well.
const ACTIONS: [(&str, &str); 2] = [("F2", "mouse"), ("Esc", "quit")];

/// How many results to show.
const LIMIT: usize = 20;

/// The state of the interface; drawing it is [`draw`], changing it [`App::key`] and [`App::mouse`].
#[derive(Debug)]
pub struct App<'a> {
    workspace: &'a Workspace,
    query: String,
    hits: Vec<Hit>,
    selected: Option<usize>,
    message: String,
    /// Whether the interface has the mouse.
    pub mouse: bool,
    /// Whether to end.
    pub quit: bool,
    list: Rect,
    actions: Vec<(Rect, KeyCode)>,
}

impl<'a> App<'a> {
    /// The interface on a workspace.
    pub fn new(workspace: &'a Workspace) -> Self {
        let (streets, addresses, _) = workspace.size();
        App {
            workspace,
            query: String::new(),
            hits: Vec::new(),
            selected: None,
            message: format!("{addresses} addresses in {streets} streets – type an address"),
            mouse: true,
            quit: false,
            list: Rect::default(),
            actions: Vec::new(),
        }
    }

    fn search(&mut self) {
        match self.workspace.find(
            birdokulo_service::Query::Text(&self.query),
            birdokulo_service::Options { complete: true, ..birdokulo_service::Options::limit(LIMIT) },
        ) {
            Ok(hits) => {
                self.message = format!("{} results", hits.len());
                self.hits = hits;
            }
            Err(error) => {
                self.message = error.to_string();
                self.hits.clear();
            }
        }
        self.selected = (!self.hits.is_empty()).then_some(0);
    }

    /// Handles a key.
    pub fn key(&mut self, key: KeyEvent) {
        let count = self.hits.len();
        match key.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::F(2) => self.mouse = !self.mouse,
            KeyCode::Down if count > 0 => self.selected = Some(self.selected.map_or(0, |s| (s + 1).min(count - 1))),
            KeyCode::Up if count > 0 => self.selected = Some(self.selected.map_or(0, |s| s.saturating_sub(1))),
            KeyCode::Backspace => {
                self.query.pop();
                self.search();
            }
            KeyCode::Char(c) => {
                self.query.push(c);
                self.search();
            }
            _ => {}
        }
    }

    /// Handles the mouse.
    pub fn mouse(&mut self, event: MouseEvent) {
        let at = Position::new(event.column, event.row);
        match event.kind {
            MouseEventKind::ScrollDown => self.key(KeyCode::Down.into()),
            MouseEventKind::ScrollUp => self.key(KeyCode::Up.into()),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(&(_, key)) = self.actions.iter().find(|(area, _)| area.contains(at)) {
                    self.key(key.into());
                } else if self.list.contains(at) {
                    let row = usize::from(at.y - self.list.y).checked_sub(1);
                    if let Some(row) = row.filter(|row| *row < self.hits.len()) {
                        self.selected = Some(row);
                    }
                }
            }
            _ => {}
        }
    }
}

/// One result in one line.
fn row(hit: &Hit) -> String {
    let quality = quality_name(hit);
    format!("{:<14} {}  ({:.5}, {:.5})", quality, hit.label, hit.lat, hit.lon)
}

fn quality_name(hit: &Hit) -> &'static str {
    match hit.quality {
        birdokulo_core::Quality::Exact => "exact",
        birdokulo_core::Quality::Block => "block",
        birdokulo_core::Quality::PartialBlock => "partial block",
        birdokulo_core::Quality::Interpolated => "interpolated",
        birdokulo_core::Quality::Street => "street",
        birdokulo_core::Quality::Place => "place",
        birdokulo_core::Quality::Name => "name",
    }
}

/// Draws the interface and remembers where the clickable parts are.
pub fn draw(frame: &mut Frame, app: &mut App) {
    let [input, list, detail, bar] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(3), Constraint::Length(3), Constraint::Length(1)])
            .areas(frame.area());
    frame.render_widget(
        Paragraph::new(format!("{}▏", app.query)).block(Block::bordered().title(" birdokulo – address ")),
        input,
    );
    let rows: Vec<ListItem> = app.hits.iter().map(|hit| ListItem::new(row(hit))).collect();
    let mut state = ListState::default().with_selected(app.selected);
    let highlight = Style::default().add_modifier(Modifier::REVERSED);
    frame.render_stateful_widget(
        List::new(rows).block(Block::bordered().title(" results ")).highlight_style(highlight),
        list,
        &mut state,
    );
    app.list = list;
    let text = match app.selected.and_then(|at| app.hits.get(at)) {
        Some(hit) if !hit.missing.is_empty() => {
            format!(
                "missing: {} · sources: {} · score {:.2}",
                hit.missing.join(", "),
                hit.sources.join(", "),
                hit.score
            )
        }
        Some(hit) => format!("sources: {} · score {:.2}", hit.sources.join(", "), hit.score),
        None => app.message.clone(),
    };
    let text = match app.selected.and_then(|at| app.hits.get(at)) {
        Some(hit) if !hit.attribution.is_empty() => format!("{text} · data: {}", hit.attribution.join(" · ")),
        _ => text,
    };
    frame.render_widget(Paragraph::new(text).block(Block::bordered()), detail);
    app.actions.clear();
    let mut spans = Vec::new();
    let mut x = bar.x;
    for (key, label) in ACTIONS {
        let label = if key == "F2" && !app.mouse { "mouse off" } else { label };
        let text = format!(" {key} {label} ");
        let width = text.chars().count() as u16;
        let code = if key == "F2" { KeyCode::F(2) } else { KeyCode::Esc };
        app.actions.push((Rect::new(x, bar.y, width, 1), code));
        spans.push(Span::styled(text, highlight));
        spans.push(Span::raw(" "));
        x += width + 1;
    }
    frame.render_widget(Line::from(spans), bar);
}

/// Runs the terminal interface on a workspace until it is left.
pub fn run(workspace: &Workspace) -> Result<(), TuiError> {
    let mut app = App::new(workspace);
    let mut terminal = ratatui::try_init()?;
    let mut mouse = false;
    let result = (|| -> Result<(), TuiError> {
        while !app.quit {
            if app.mouse != mouse {
                mouse = app.mouse;
                if mouse {
                    execute!(std::io::stdout(), EnableMouseCapture)?;
                } else {
                    execute!(std::io::stdout(), DisableMouseCapture)?;
                }
            }
            terminal.draw(|frame| draw(frame, &mut app))?;
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => app.key(key),
                Event::Mouse(event) if app.mouse => app.mouse(event),
                _ => {}
            }
        }
        Ok(())
    })();
    if mouse {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
    }
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE }
    }

    #[test]
    fn typing_searches_and_clicks_select() {
        let workspace =
            Workspace::load(&[concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv")]).unwrap();
        let mut app = App::new(&workspace);
        let mut terminal = Terminal::new(TestBackend::new(80, 14)).unwrap();
        for c in "Bismarckstraße 27".chars() {
            app.key(KeyCode::Char(c).into());
        }
        assert!(app.hits.len() >= 2, "{:?}", app.hits);
        assert_eq!(app.selected, Some(0));
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        app.mouse(click(5, 5));
        assert_eq!(app.selected, Some(1));
        app.mouse(click(1, 13));
        assert!(!app.mouse, "F2 mouse");
        app.mouse(click(79, 13));
        assert!(!app.quit, "nothing there");
        app.key(KeyCode::Esc.into());
        assert!(app.quit);
    }
}
