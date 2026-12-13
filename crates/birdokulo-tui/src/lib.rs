// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal interface of birdokulo: type an address, the results follow as you type; type a point – latitude and
//! longitude, `52.5208, 13.4094` – and the addresses nearest to it follow (reverse geocoding, spec § 5.7); F3 shows
//! those near the selected result. Keyboard and mouse – a click on a result selects it, on an action does what its key
//! does, the wheel moves like the arrow keys. It works through the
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
const ACTIONS: [(&str, &str); 3] = [("F2", "mouse"), ("F3", "nearby"), ("Esc", "quit")];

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
            message: format!("{addresses} addresses in {streets} streets – type an address, or a point: lat, lon"),
            mouse: true,
            quit: false,
            list: Rect::default(),
            actions: Vec::new(),
        }
    }

    fn search(&mut self) {
        if let Some((lat, lon)) = point(&self.query) {
            match self.workspace.reverse(lat, lon, LIMIT, None) {
                Ok(hits) => {
                    self.message = format!("{} addresses within 1 km of {lat:.5}, {lon:.5}", hits.len());
                    self.hits = hits;
                }
                Err(error) => {
                    self.message = error.to_string();
                    self.hits.clear();
                }
            }
            self.selected = (!self.hits.is_empty()).then_some(0);
            return;
        }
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
            KeyCode::F(3) => {
                if let Some(hit) = self.selected.and_then(|at| self.hits.get(at)) {
                    self.query = format!("{:.6}, {:.6}", hit.lat, hit.lon);
                    self.search();
                }
            }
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

/// A point typed as latitude and longitude – `52.5208, 13.4094` or `52.5208 13.4094` –, if the query is one.
fn point(query: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = query.split([',', ' ', ';']).filter(|p| !p.is_empty()).collect();
    let [lat, lon] = parts[..] else { return None };
    // A number with a decimal point each: "10115 Berlin" or "7 9" are no point.
    if !(lat.contains('.') && lon.contains('.')) {
        return None;
    }
    let (lat, lon) = (lat.parse::<f64>().ok()?, lon.parse::<f64>().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// One result in one line; a result of a reverse search with its distance.
fn row(hit: &Hit) -> String {
    let quality = quality_name(hit);
    match hit.distance {
        Some(metres) => format!("{metres:>7.0} m  {}  ({:.5}, {:.5})", hit.label, hit.lat, hit.lon),
        None => format!("{:<14} {}  ({:.5}, {:.5})", quality, hit.label, hit.lat, hit.lon),
    }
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
        let code = match key {
            "F2" => KeyCode::F(2),
            "F3" => KeyCode::F(3),
            _ => KeyCode::Esc,
        };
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
        // F3: the addresses near the selected result, the nearest first, with their distance.
        app.key(KeyCode::F(3).into());
        assert!(app.query.contains(", "), "{}", app.query);
        assert!(app.hits.iter().all(|h| h.distance.is_some()) && !app.hits.is_empty());
        assert_eq!(app.hits[0].distance, Some(0.0));
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        // A point typed by hand, and things that are not one.
        app.query.clear();
        for c in "52.1001 13.1001".chars() {
            app.key(KeyCode::Char(c).into());
        }
        assert_eq!(app.hits[0].distance, Some(0.0), "{}", app.message);
        assert_eq!(point("10115 Berlin"), None);
        assert_eq!(point("7 9"), None);
        assert_eq!(point("95.0, 13.0"), None);
        assert_eq!(point("52.5;13.4"), Some((52.5, 13.4)));
        app.key(KeyCode::Esc.into());
        assert!(app.quit);
    }
}
