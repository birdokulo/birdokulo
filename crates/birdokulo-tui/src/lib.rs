// SPDX-License-Identifier: AGPL-3.0-or-later
//! The terminal interface of birdokulo: type an address, the results follow as you type; type a point – latitude and
//! longitude, `52.5208, 13.4094` – and the addresses nearest to it follow (reverse geocoding, spec § 5.7); F3 shows
//! those near the selected result. Keyboard and mouse – a click on a result selects it, on an action does what its key
//! does, the wheel moves like the arrow keys. It works through the
//! workspace of `birdokulo-service` only, like every other interface.
//!
//! With a tile set (`--map`) a map sits beside the results (`docs/tui.md`): drawn from the tiles into character
//! cells, results marked on it; Tab moves the focus to it, a click on it searches backwards from that point.

pub mod map;

use ratatui::{
    Frame,
    crossterm::{
        cursor,
        event::{
            self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
            MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
        style::Print,
        terminal,
    },
    layout::{Constraint, Layout, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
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

/// The actions at the bottom: what they do and their key – clickable as well. F4 only with a map.
const ACTIONS: [(&str, &str); 4] = [("F2", "mouse"), ("F3", "nearby"), ("F4", "map"), ("Esc", "quit")];

/// From this many columns the map sits beside the results (`docs/tui.md`, "Interaction").
pub const MAP_MIN_WIDTH: u16 = 100;
/// Narrower, but at least this many rows high: the map sits below them; else it is hidden.
pub const MAP_MIN_HEIGHT: u16 = 32;
/// Rows the search and its results keep when the map is below them.
const SEARCH_ROWS: u16 = 16;
/// The zoom a selected result is shown at, at least.
const RESULT_ZOOM: f64 = 16.0;
/// How long a frame of the map's flights waits for input (about 30 frames a second).
const FLIGHT_FRAME: std::time::Duration = std::time::Duration::from_millis(33);

/// Where the keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Search,
    Map,
}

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
    /// The map, if there is a tile set.
    pub map: Option<map::MapView>,
    /// Whether the map is shown (F4, `m`).
    pub map_shown: bool,
    pub focus: Focus,
    /// Where a drag on the map started (and moved to so far), and whether it moved.
    drag: Option<(u16, u16, bool)>,
    /// The block characters this terminal draws one cell wide (`g` switches among them).
    pub glyphs: Vec<map::Glyphs>,
    /// The full attribution shown in place of the map (`a`); the next key or click closes it.
    pub attribution: bool,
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
            map: None,
            map_shown: true,
            focus: Focus::Search,
            drag: None,
            glyphs: vec![map::Glyphs::Quadrants, map::Glyphs::Sextants, map::Glyphs::Octants],
            attribution: false,
        }
    }

    /// The interface with a map beside the results.
    pub fn with_map(mut self, map: map::MapView) -> Self {
        self.map = Some(map);
        self
    }

    /// Whether the map takes keys and the mouse now: there, shown and drawn.
    fn map_active(&self) -> bool {
        self.map_shown && self.map.as_ref().is_some_and(|m| m.area.width > 0)
    }

    /// Centres the map on the selected result.
    fn follow(&mut self) {
        if let (Some(map), Some(hit)) = (self.map.as_mut(), self.selected.and_then(|at| self.hits.get(at))) {
            map.fly_to(hit.lat, hit.lon, RESULT_ZOOM);
        }
    }

    /// Searches backwards from a point.
    fn search_point(&mut self, lat: f64, lon: f64) {
        self.query = format!("{lat:.6}, {lon:.6}");
        self.search();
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
            self.follow();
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
        self.follow();
    }

    /// Handles a key.
    pub fn key(&mut self, key: KeyEvent) {
        if self.attribution {
            self.attribution = false;
            return;
        }
        let count = self.hits.len();
        if self.focus == Focus::Map && self.map_active() && self.map_key(key) {
            return;
        }
        match key.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::F(2) => self.mouse = !self.mouse,
            KeyCode::F(4) if self.map.is_some() => {
                self.map_shown = !self.map_shown;
                if !self.map_shown {
                    self.focus = Focus::Search;
                }
            }
            KeyCode::Tab | KeyCode::BackTab if self.map_active() => {
                self.focus = if self.focus == Focus::Search { Focus::Map } else { Focus::Search };
            }
            KeyCode::F(3) => {
                if let Some((lat, lon)) = self.selected.and_then(|at| self.hits.get(at)).map(|h| (h.lat, h.lon)) {
                    self.search_point(lat, lon);
                }
            }
            KeyCode::Down if count > 0 => {
                self.selected = Some(self.selected.map_or(0, |s| (s + 1).min(count - 1)));
                self.follow();
            }
            KeyCode::Up if count > 0 => {
                self.selected = Some(self.selected.map_or(0, |s| s.saturating_sub(1)));
                self.follow();
            }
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

    /// A key for the focused map; false if the map does not take it (Esc, F-keys, Tab go on as usual).
    fn map_key(&mut self, key: KeyEvent) -> bool {
        let Some(map) = self.map.as_mut() else { return false };
        match key.code {
            KeyCode::Left | KeyCode::Char('h') => map.pan(-0.25, 0.0),
            KeyCode::Right | KeyCode::Char('l') => map.pan(0.25, 0.0),
            KeyCode::Up | KeyCode::Char('k') => map.pan(0.0, -0.25),
            KeyCode::Down | KeyCode::Char('j') => map.pan(0.0, 0.25),
            KeyCode::Char('+' | '=') => map.zoom_by(map::ZOOM_STEP, None),
            KeyCode::Char('-') => map.zoom_by(-map::ZOOM_STEP, None),
            KeyCode::Char('t') => map.next_theme(),
            KeyCode::Char('n') => map.names = !map.names,
            KeyCode::Char('a') => self.attribution = true,
            KeyCode::Char('v') => map.look = map.look.next(map.cell_pixels.is_some() && map.image.is_some()),
            KeyCode::Char('g') => {
                // The next that this terminal draws one cell wide; quadrants always are.
                let mut next = map.glyphs.next();
                while !self.glyphs.contains(&next) {
                    next = next.next();
                }
                map.glyphs = next;
            }
            KeyCode::Char('m') => {
                self.map_shown = false;
                self.focus = Focus::Search;
            }
            _ => return false,
        }
        true
    }

    /// The mouse on the map: the wheel zooms around the pointer, a drag moves the map, a click searches backwards
    /// from that point. False if the event is not the map's.
    fn map_mouse(&mut self, event: MouseEvent) -> bool {
        let at = (event.column, event.row);
        let Some(map) = self.map.as_mut().filter(|_| self.map_shown) else { return false };
        let on_map = map.point_at(at).is_some();
        match event.kind {
            MouseEventKind::ScrollUp if on_map => map.zoom_by(map::ZOOM_STEP, Some(at)),
            MouseEventKind::ScrollDown if on_map => map.zoom_by(-map::ZOOM_STEP, Some(at)),
            MouseEventKind::Down(MouseButton::Left) if on_map => {
                self.drag = Some((event.column, event.row, false));
                self.focus = Focus::Map;
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some((x, y, _)) = self.drag else { return false };
                map.drag(i32::from(event.column) - i32::from(x), i32::from(event.row) - i32::from(y));
                self.drag = Some((event.column, event.row, true));
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some((_, _, moved)) = self.drag.take() else { return false };
                if !moved && let Some((lat, lon)) = map.point_at(at) {
                    self.search_point(lat, lon);
                }
            }
            _ => return false,
        }
        true
    }

    /// Handles the mouse.
    pub fn mouse(&mut self, event: MouseEvent) {
        if self.attribution {
            if matches!(event.kind, MouseEventKind::Down(_)) {
                self.attribution = false;
            }
            return;
        }
        if self.map_mouse(event) {
            return;
        }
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
                        self.follow();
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
    let [main, bar] = Layout::vertical([Constraint::Min(7), Constraint::Length(1)]).areas(frame.area());
    let (search, map_area) = match (app.map.is_some() && app.map_shown, main.width, main.height) {
        (true, w, _) if w >= MAP_MIN_WIDTH => {
            let [left, right] =
                Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(main);
            (left, Some(right))
        }
        (true, _, h) if h >= MAP_MIN_HEIGHT => {
            let [top, bottom] = Layout::vertical([Constraint::Length(SEARCH_ROWS), Constraint::Min(0)]).areas(main);
            (top, Some(bottom))
        }
        _ => (main, None),
    };
    let [input, list, detail] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(3), Constraint::Length(3)]).areas(search);
    let focus = app.focus;
    let focused = |f: Focus| {
        if focus == f && map_area.is_some() { Style::default().add_modifier(Modifier::BOLD) } else { Style::default() }
    };
    frame.render_widget(
        Paragraph::new(format!("{}▏", app.query))
            .block(Block::bordered().title(" birdokulo – address ").border_style(focused(Focus::Search))),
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
    match (map_area, app.map.as_mut()) {
        (Some(area), Some(map)) => {
            let [map_box, status] = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);
            let title = match map.look {
                map::Look::Blocks => format!(" map – {} · {} ", map.theme().id(), map.glyphs.name()),
                map::Look::Pixels => {
                    let by = map.image.as_ref().map_or("", |i| i.protocol.name());
                    format!(" map – {} · pixels ({by}) ", map.theme().id())
                }
                look => format!(" map – {} · {} ", map.theme().id(), look.name()),
            };
            let block = Block::bordered().title(title).border_style(focused(Focus::Map));
            let inner = block.inner(map_box);
            frame.render_widget(block, map_box);
            if app.attribution {
                // In place of the map, which keeps its area for the mouse; an image goes and comes back after.
                map.area = inner;
                if let Some(image) = map.image.as_mut() {
                    image.hide();
                }
                let mut lines: Vec<Line> =
                    vec![Line::styled("Map data", Style::default().add_modifier(Modifier::BOLD))];
                lines.extend(map.attribution_lines().into_iter().map(Line::from));
                lines.push(Line::from(""));
                lines.push(Line::styled("any key closes", Style::default().add_modifier(Modifier::DIM)));
                frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
            } else {
                let markers: Vec<(f64, f64, bool)> =
                    app.hits.iter().enumerate().map(|(i, h)| (h.lat, h.lon, Some(i) == app.selected)).collect();
                map.render(inner, frame.buffer_mut(), &markers);
            }
            let (lat, lon) = map.centre();
            let line = format!(" z {:.1} · {lat:.4}, {lon:.4} · [a] {}", map.zoom(), map.attribution());
            frame.render_widget(Paragraph::new(line), status);
        }
        (_, Some(map)) => {
            map.area = Rect::default();
            if let Some(image) = map.image.as_mut() {
                image.hide();
            }
            if app.focus == Focus::Map {
                app.focus = Focus::Search;
            }
        }
        _ => {}
    }
    app.actions.clear();
    let mut spans = Vec::new();
    let mut x = bar.x;
    for (key, label) in ACTIONS {
        if key == "F4" && app.map.is_none() {
            continue;
        }
        let label = if key == "F2" && !app.mouse { "mouse off" } else { label };
        let text = format!(" {key} {label} ");
        let width = text.chars().count() as u16;
        let code = match key {
            "F2" => KeyCode::F(2),
            "F3" => KeyCode::F(3),
            "F4" => KeyCode::F(4),
            _ => KeyCode::Esc,
        };
        app.actions.push((Rect::new(x, bar.y, width, 1), code));
        spans.push(Span::styled(text, highlight));
        spans.push(Span::raw(" "));
        x += width + 1;
    }
    frame.render_widget(Line::from(spans), bar);
}

/// Runs the terminal interface on a workspace until it is left; with a map beside the results if one is given.
pub fn run(workspace: &Workspace, map: Option<map::MapView>) -> Result<(), TuiError> {
    let mut app = App::new(workspace);
    if let Some(map) = map {
        app = app.with_map(map);
    }
    let mut terminal = ratatui::try_init()?;
    if app.map.is_some() {
        let answers;
        (app.glyphs, answers) = drawn_one_cell_wide();
        let wanted = app.map.as_ref().and_then(|m| m.protocol);
        // A terminal that does not say where its cursor is answers nothing else either: each question would only
        // wait for crossterm's timeout.
        let protocol = if answers { map::image::detect(wanted) } else { None };
        let cell = if answers { map::image::cell_pixels() } else { None };
        // Through tmux the size of a cell may be unknown; placeholders scale the image to its cells anyway.
        let pixels = protocol.and_then(|p| cell.or((p == map::image::Protocol::KittyTmux).then_some((10, 20))));
        if let (Some(map), Some((w, h))) = (app.map.as_mut().filter(|m| m.aspect_auto), cell) {
            map.set_aspect(f64::from(h) / f64::from(w));
        }
        // Characters of ambiguous East Asian width (`♣`, and the box-drawing lines of every border): one cell wide
        // in most terminals, two where set to draw them as in East Asian fonts.
        if answers && cells_wide('♣').is_some_and(|w| w != 1) {
            app.message = "characters of ambiguous width are drawn two cells wide here – borders and lines break; \
                           the map's patterns take narrow ones"
                .into();
            if let Some(map) = app.map.as_mut() {
                map.wide_ambiguous = true;
            }
        }
        // Not `terminal.clear()`, which asks the terminal for the cursor too; the screen is blank as ratatui assumes.
        execute!(std::io::stdout(), terminal::Clear(terminal::ClearType::All))?;
        // Auto: the finest the terminal draws itself, so no font lacks them (which no answer would show).
        if let Some(map) = app.map.as_mut().filter(|m| m.glyphs_auto) {
            let version = if answers { map::ask::version() } else { None };
            // Alacritty and Windows Terminal do not answer; their environment names them, but not their version.
            if let Some((name, since)) =
                version.is_none().then(|| unnamed_terminal(|v| std::env::var(v).ok())).flatten()
                && app.glyphs.contains(&map::Glyphs::Sextants)
            {
                app.message = format!("{name} draws sextants itself from {since} on – g switches to them");
            }
            let drawn = version.map_or(map::Glyphs::Quadrants, |v| map::Glyphs::drawn_by(&v));
            map.glyphs = [map::Glyphs::Octants, map::Glyphs::Sextants]
                .into_iter()
                .find(|g| *g <= drawn && app.glyphs.contains(g))
                .unwrap_or(map::Glyphs::Quadrants);
        }
        if let Some(map) = app.map.as_mut().filter(|m| !app.glyphs.contains(&m.glyphs)) {
            app.message = format!("{} drawn two cells wide here – quadrants instead", map.glyphs.name());
            map.glyphs = map::Glyphs::Quadrants;
        }
        if let Some(map) = app.map.as_mut() {
            map.cell_pixels = pixels;
            map.image = protocol.filter(|_| pixels.is_some()).map(map::image::Image::new);
            if map.look == map::Look::Pixels && map.image.is_none() {
                app.message = "no images here – blocks instead".into();
                map.look = map::Look::Blocks;
            }
        }
    }
    let mut mouse = false;
    let clock = std::time::Instant::now();
    let result = (|| -> Result<(), TuiError> {
        while !app.quit {
            // A flight of the map (to a selected result) goes on with the clock.
            if let Some(map) = app.map.as_mut() {
                map.animate(clock.elapsed().as_secs_f64() * 1e3);
            }
            if app.mouse != mouse {
                mouse = app.mouse;
                if mouse {
                    execute!(std::io::stdout(), EnableMouseCapture)?;
                } else {
                    execute!(std::io::stdout(), DisableMouseCapture)?;
                }
            }
            // The cells and the image as one update (synchronized output, DEC mode 2026): a terminal that knows it
            // shows neither half alone – no blank cells where names were before the new image is there; others
            // ignore it.
            let images = app.map.as_ref().is_some_and(|m| m.image.is_some());
            if images {
                execute!(std::io::stdout(), terminal::BeginSynchronizedUpdate)?;
            }
            terminal.draw(|frame| draw(frame, &mut app))?;
            if let Some(image) = app.map.as_mut().and_then(|m| m.image.as_mut()) {
                image.flush(&mut std::io::stdout())?;
            }
            if images {
                execute!(std::io::stdout(), terminal::EndSynchronizedUpdate)?;
            }
            // While the map flies, a frame every `FLIGHT_FRAME` unless a key or the mouse comes first.
            if app.map.as_ref().is_some_and(|m| m.is_animating()) && !event::poll(FLIGHT_FRAME)? {
                continue;
            }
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
    if let Some(image) = app.map.as_mut().and_then(|m| m.image.as_mut()) {
        image.hide();
        let _ = image.flush(&mut std::io::stdout());
    }
    ratatui::restore();
    result
}

/// A terminal that does not answer XTVERSION, by its environment, and the version from which it draws sextants
/// itself: Alacritty (`ALACRITTY_WINDOW_ID`, set for its shells on Unix) and Windows Terminal (`WT_SESSION`). Not in
/// tmux or screen, which a variable of the terminal outside may reach. The version is not in the environment, and an
/// older one takes sextants from its font, which may draw empty boxes – so this only suggests them.
fn unnamed_terminal(var: impl Fn(&str) -> Option<String>) -> Option<(&'static str, &'static str)> {
    let set = |name: &str| var(name).is_some_and(|v| !v.is_empty());
    if set("TMUX") || set("STY") || var("TERM").is_some_and(|t| t.starts_with("screen") || t.starts_with("tmux")) {
        return None;
    }
    if set("ALACRITTY_WINDOW_ID") {
        Some(("Alacritty", "0.13.2"))
    } else if set("WT_SESSION") {
        Some(("Windows Terminal", "1.25"))
    } else {
        None
    }
}

/// How many cells wide the terminal draws a character: written at the top left, then the cursor asked for
/// (`CSI 6n`); `None` where no answer came.
fn cells_wide(ch: char) -> Option<u16> {
    let mut stdout = std::io::stdout();
    execute!(stdout, cursor::MoveTo(0, 0), terminal::Clear(terminal::ClearType::CurrentLine), Print(ch)).ok()?;
    // Wrapped to the next row: wider than the screen, as good as too wide.
    cursor::position().ok().map(|(col, row)| if row == 0 { col } else { u16::MAX })
}

/// The block characters this terminal draws one cell wide, found by writing one of each and asking where the cursor
/// went (`CSI 6n`). Sextants and octants lie outside the Basic Multilingual Plane; a terminal whose font lacks them
/// may draw a fallback two cells wide, which breaks every line of the map. A terminal that does not answer gets
/// quadrants only; the second value is false then.
fn drawn_one_cell_wide() -> (Vec<map::Glyphs>, bool) {
    let mut out = vec![map::Glyphs::Quadrants];
    let mut answers = true;
    for (glyphs, probe) in [(map::Glyphs::Sextants, '\u{1FB00}'), (map::Glyphs::Octants, '\u{1CD00}')] {
        match cells_wide(probe) {
            Some(1) => out.push(glyphs),
            Some(_) => {}
            // No answer: asking again would only wait again.
            None => {
                answers = false;
                break;
            }
        }
    }
    (out, answers)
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

    #[test]
    fn terminals_that_do_not_answer_are_named_by_their_environment() {
        let env = |pairs: &'static [(&str, &str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert_eq!(unnamed_terminal(env(&[("ALACRITTY_WINDOW_ID", "94")])), Some(("Alacritty", "0.13.2")));
        assert_eq!(unnamed_terminal(env(&[("WT_SESSION", "0f6c…")])), Some(("Windows Terminal", "1.25")));
        assert_eq!(unnamed_terminal(env(&[("WT_SESSION", "x"), ("TMUX", "/tmp/tmux-1/default,1,0")])), None);
        assert_eq!(unnamed_terminal(env(&[("ALACRITTY_WINDOW_ID", "1"), ("TERM", "screen-256color")])), None);
        assert_eq!(unnamed_terminal(env(&[("TERM", "xterm-256color")])), None);
    }

    #[test]
    fn the_map_beside_the_results_takes_focus_zoom_and_clicks() {
        let workspace =
            Workspace::load(&[concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv")]).unwrap();
        let dir = std::env::temp_dir().join(format!("birdokulo-tui-app-{}", std::process::id()));
        let id = birdokulo_map_format::TileId::new(0, 0, 0);
        std::fs::create_dir_all(dir.join("0/0")).unwrap();
        std::fs::write(dir.join(id.path()), birdokulo_map_format::Tile::default().encode(id)).unwrap();
        let source = map::TileSource::open(&dir).unwrap();
        let mut app = App::new(&workspace).with_map(map::MapView::new(source, "cigno", map::ColourMode::True, 2.0));
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        for c in "Bismarckstraße 27".chars() {
            app.key(KeyCode::Char(c).into());
        }
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let screen: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("map – cigno"), "the map is drawn beside the results");
        assert!(screen.contains("OpenStreetMap"), "with its attribution");
        let map_zoom = app.map.as_ref().unwrap().zoom();
        assert!(map_zoom >= 16.0, "centred on the selected result: zoom {map_zoom}");
        // Tab: keys go to the map; `-` zooms out, letters do not reach the search.
        app.key(KeyCode::Tab.into());
        assert_eq!(app.focus, Focus::Map);
        app.key(KeyCode::Char('-').into());
        assert_eq!(app.map.as_ref().unwrap().zoom(), map_zoom - 0.5);
        app.key(KeyCode::Char('t').into());
        assert_eq!(app.query, "Bismarckstraße 27");
        // `a`: the full attribution in place of the map; the next key closes it and does nothing else.
        app.key(KeyCode::Char('a').into());
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let screen: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("openstreetmap.org/copyright"), "the full attribution");
        app.key(KeyCode::Esc.into());
        assert!(!app.attribution && !app.quit);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        // A click on the map without moving: the addresses near that point.
        let area = app.map.as_ref().unwrap().area;
        let at = (area.x + area.width / 2, area.y + area.height / 2);
        let mouse = |kind| MouseEvent { kind, column: at.0, row: at.1, modifiers: KeyModifiers::NONE };
        app.mouse(mouse(MouseEventKind::Down(MouseButton::Left)));
        app.mouse(mouse(MouseEventKind::Up(MouseButton::Left)));
        assert!(app.query.contains(", "), "{}", app.query);
        assert!(app.hits.iter().all(|h| h.distance.is_some()) && !app.hits.is_empty(), "{}", app.message);
        // F4 hides the map; too narrow a terminal does too.
        app.key(KeyCode::F(4).into());
        assert!(!app.map_shown);
        assert_eq!(app.focus, Focus::Search);
        app.key(KeyCode::F(4).into());
        // Narrow but high: the map below the results; narrow and low: none.
        let mut tall = Terminal::new(TestBackend::new(80, 60)).unwrap();
        tall.draw(|frame| draw(frame, &mut app)).unwrap();
        let area = app.map.as_ref().unwrap().area;
        assert!(area.y > SEARCH_ROWS && area.width > 70, "below the results: {area:?}");
        let mut narrow = Terminal::new(TestBackend::new(80, 20)).unwrap();
        narrow.draw(|frame| draw(frame, &mut app)).unwrap();
        let screen: String = narrow.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(!screen.contains("map –"), "no map below {MAP_MIN_WIDTH} columns and {MAP_MIN_HEIGHT} rows");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
