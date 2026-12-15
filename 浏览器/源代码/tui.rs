// Fathom TUI — peramban graf terminal, Rust murni + ANSI.
//
// The interface is declared in the project's own interface language (`fthui`,
// see ui_lang.rs and 界面文档/终端界面.fthui): a palette, bars, one grid and its
// panels.  This module converts that document into the internal `Node` tree,
// lays it out in terminal cells, paints a cell grid and emits ANSI true-colour
// escapes (or plain text with --dump).
//
// No HTML, JS, CSS, Canvas, WebView, raw mode or external crate is used.

use crate::interp;

pub mod browser;
use std::collections::HashMap;
use std::env;
use std::io::{self, BufRead, IsTerminal, Write};

const EXAMPLES: [(&str, &str, &str); 4] = [
    (
        "keluarga",
        "keluarga.fth",
        include_str!("../../示例/keluarga.fth"),
    ),
    (
        "sosial",
        "sosial.fth",
        include_str!("../../示例/sosial.fth"),
    ),
    (
        "siklus",
        "siklus.fth",
        include_str!("../../示例/siklus.fth"),
    ),
    (
        "berkas",
        "berkas.fth",
        include_str!("../../示例/berkas.fth"),
    ),
];

const INK: Rgb = Rgb(232, 247, 241);
const ACCENT: Rgb = Rgb(242, 166, 90);
const MINT: Rgb = Rgb(127, 224, 195);
const WARN: Rgb = Rgb(255, 126, 116);
const MUTED: Rgb = Rgb(126, 158, 170);
const HELP_BG: Rgb = Rgb(10, 38, 53);

const DEFAULT_UI: &str = include_str!("../界面文档/终端界面.fthui");

// ---------------------------------------------------------------------------
// Small colour / geometry primitives
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rgb(u8, u8, u8);

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let f = |x: u8, y: u8| -> u8 {
        let v = x as f64 * t + y as f64 * (1.0 - t);
        v.round().clamp(0.0, 255.0) as u8
    };
    Rgb(f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

#[derive(Clone, Copy, Debug)]
enum Size {
    // Fixed terminal tracks remain supported by the layout engine; the shipped
    // interface happens to use only percentage and fractional tracks.
    #[allow(dead_code)]
    Fixed(usize),
    Fill(f64),
    Percent(f64),
}

// ---------------------------------------------------------------------------
// Interface node data model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Node {
    id: String,
    kind: String,
    lebar: Option<usize>,
    tinggi: Option<usize>,
    latar: Option<Rgb>,
    tinta: Option<Rgb>,
    judul: Option<String>,
    glif: Option<String>,
    aksi: Option<String>,
    alamat: Option<String>,
    bantuan: Vec<String>,
    kolom: Vec<Size>,
    baris: Vec<Size>,
    celah: usize,
    pada: Option<(usize, usize)>,
    rentangbaris: usize,
    rentangkolkolom: usize,
    children: Vec<Node>,
}

impl Node {
    fn new(id: &str, kind: &str) -> Self {
        Node {
            id: id.to_string(),
            kind: kind.to_string(),
            lebar: None,
            tinggi: None,
            latar: None,
            tinta: None,
            judul: None,
            glif: None,
            aksi: None,
            alamat: None,
            bantuan: Vec::new(),
            kolom: Vec::new(),
            baris: Vec::new(),
            celah: 1,
            pada: None,
            rentangbaris: 1,
            rentangkolkolom: 1,
            children: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Interface document: semantic node tree parsed from fthui
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Spec {
    nodes: Vec<Node>,
    index: HashMap<String, usize>,
    children: HashMap<String, Vec<String>>,
}

impl Spec {
    fn from_document(root: Node) -> Spec {
        let mut spec = Spec {
            nodes: Vec::new(),
            index: HashMap::new(),
            children: HashMap::new(),
        };
        collect_nodes(root, &mut spec);
        spec
    }

    fn node(&self, id: &str) -> Option<&Node> {
        self.index.get(id).and_then(|&idx| self.nodes.get(idx))
    }

    fn children(&self, id: &str) -> &[String] {
        self.children
            .get(id)
            .map(|ids| ids.as_slice())
            .unwrap_or(&[])
    }

    fn root(&self) -> &Node {
        self.nodes
            .iter()
            .find(|node| node.kind == "layar")
            .unwrap_or(&self.nodes[0])
    }
}

fn collect_nodes(mut node: Node, spec: &mut Spec) {
    let index = spec.nodes.len();
    let id = node.id.clone();
    let kids: Vec<String> = node.children.iter().map(|child| child.id.clone()).collect();
    let children = std::mem::take(&mut node.children);
    spec.index.insert(id.clone(), index);
    if !kids.is_empty() {
        spec.children.insert(id, kids);
    }
    spec.nodes.push(node);
    for child in children {
        collect_nodes(child, spec);
    }
}

fn from_ui(ui: &crate::ui_lang::UiNode) -> Node {
    use crate::ui_lang::NodeKind;
    let kind = match ui.kind {
        NodeKind::Layar => "layar",
        NodeKind::Kisi => "papan",
        NodeKind::Bilah => match ui.role.as_str() {
            "judul" => "bilahjudul",
            "berkas" => "bilahberkas",
            "alamat" => "bilahalamat",
            "status" => "bilahstatus",
            _ => "bilah",
        },
        NodeKind::Panel => match ui.role.as_str() {
            "katalog" => "katalog",
            "sumber" => "penyunting",
            "peta" => "atlas",
            "catatan" => "log",
            _ => "panel",
        },
    };
    let mut node = Node::new(&ui.id, kind);
    node.lebar = ui.lebar;
    node.tinggi = ui.tinggi;
    node.latar = ui.latar.map(to_rgb);
    node.tinta = ui.tinta.map(to_rgb);
    node.judul = ui.judul.clone();
    node.glif = ui.glif.clone();
    node.aksi = ui.aksi.clone();
    node.alamat = ui.alamat.clone();
    node.bantuan = ui.bantuan.clone();
    node.kolom = ui.kolom.iter().copied().map(track_from_ui).collect();
    node.baris = ui.baris.iter().copied().map(track_from_ui).collect();
    node.celah = ui.celah;
    node.pada = ui.pada;
    node.rentangbaris = ui.rentangbaris;
    node.rentangkolkolom = ui.rentangkolkolom;
    node.children = ui.children.iter().map(from_ui).collect();
    node
}

fn to_rgb(colour: crate::ui_lang::Rgb) -> Rgb {
    Rgb(colour.0, colour.1, colour.2)
}

fn track_from_ui(track: crate::ui_lang::Track) -> Size {
    match track {
        crate::ui_lang::Track::Fixed(value) => Size::Fixed(value),
        crate::ui_lang::Track::Percent(percent) => Size::Percent(percent),
        crate::ui_lang::Track::Fill(weight) => Size::Fill(weight),
    }
}

fn summary_text(document: &crate::ui_lang::Document) -> String {
    let mut out = document.summary();
    out.push_str("perintah: jalankan · contoh · bersihkan · bantuan · sunting · keluar · :akhir · tampilan\n");
    out.push_str("render: kisi sel ANSI truecolor · tanpa HTML/JS/CSS/Canvas/WebView\n");
    out
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

struct ScreenLayout {
    chrome: Vec<(String, Rect)>,
    grid: Vec<(String, Rect)>,
    papan: Option<Rect>,
}

fn resolve_sizes(specs: &[Size], total: usize) -> Vec<usize> {
    let n = specs.len();
    if n == 0 {
        return Vec::new();
    }
    let mut out = vec![0usize; n];
    if total == 0 {
        return out;
    }
    let mut weights = vec![0.0f64; n];
    let mut fills = Vec::new();
    let mut fixed_total = 0usize;
    for (i, size) in specs.iter().enumerate() {
        match *size {
            Size::Fixed(value) => {
                out[i] = value;
                fixed_total = fixed_total.saturating_add(value);
            }
            Size::Percent(percent) => {
                let value = (total as f64 * percent / 100.0).round().max(0.0) as usize;
                out[i] = value;
                fixed_total = fixed_total.saturating_add(value);
            }
            Size::Fill(weight) => {
                weights[i] = weight.max(1.0);
                fills.push(i);
            }
        }
    }
    if fixed_total < total {
        let remaining = total - fixed_total;
        if fills.is_empty() {
            out[n - 1] = out[n - 1].saturating_add(remaining);
        } else {
            let weight_sum: f64 = fills.iter().map(|&i| weights[i]).sum();
            let mut used = 0usize;
            for &i in &fills {
                let add = ((remaining as f64 * weights[i]) / weight_sum).floor() as usize;
                out[i] = out[i].saturating_add(add);
                used = used.saturating_add(add);
            }
            let mut leftover = remaining.saturating_sub(used);
            let mut cursor = 0usize;
            while leftover > 0 {
                let i = fills[cursor % fills.len()];
                out[i] = out[i].saturating_add(1);
                leftover -= 1;
                cursor += 1;
            }
        }
    } else {
        // Not enough room: scale every column, but keep at least one cell
        // whenever the terminal is wide enough to give each column a cell.
        let mut weight_sum = 0.0f64;
        for (i, size) in specs.iter().enumerate() {
            let base = match *size {
                Size::Fixed(value) => value,
                Size::Percent(percent) => (total as f64 * percent / 100.0).round() as usize,
                Size::Fill(_) => 1,
            };
            let weight = base.max(1) as f64;
            weight_sum += weight;
            if !matches!(size, Size::Fill(_)) {
                out[i] = 0;
            }
        }
        for i in 0..n {
            let base = match specs[i] {
                Size::Fixed(value) => value,
                Size::Percent(percent) => (total as f64 * percent / 100.0).round() as usize,
                Size::Fill(_) => 1,
            };
            let weight = base.max(1) as f64;
            out[i] = ((weight * total as f64) / weight_sum).floor() as usize;
            if total >= n {
                out[i] = out[i].max(1);
            }
        }
    }

    let mut sum: usize = out.iter().sum();
    while sum > total {
        let mut best: Option<usize> = None;
        for (i, value) in out.iter().enumerate() {
            if *value > 0 && best.map_or(true, |b| out[b] < *value) {
                best = Some(i);
            }
        }
        match best {
            Some(i) => {
                out[i] -= 1;
                sum -= 1;
            }
            None => break,
        }
    }
    let mut cursor = 0usize;
    while sum < total {
        out[cursor % n] += 1;
        sum += 1;
        cursor += 1;
    }
    out
}

fn compute_layout(spec: &Spec, width: usize, height: usize) -> ScreenLayout {
    let mut layout = ScreenLayout {
        chrome: Vec::new(),
        grid: Vec::new(),
        papan: None,
    };
    if width == 0 || height == 0 {
        return layout;
    }
    let root = spec.root();
    let mut bars = Vec::new();
    let mut status = Vec::new();
    for id in spec.children(&root.id) {
        match spec.node(id).map(|node| node.kind.as_str()) {
            Some("bilahstatus") => status.push(id.clone()),
            Some(_) => bars.push(id.clone()),
            None => {}
        }
    }
    let status_h: usize = status
        .iter()
        .filter_map(|id| spec.node(id))
        .map(|node| node.tinggi.unwrap_or(1))
        .sum::<usize>()
        .min(height);
    let top_h = height.saturating_sub(status_h);

    let mut y = 0usize;
    for (pos, id) in bars.iter().enumerate() {
        let node = match spec.node(id) {
            Some(node) => node,
            None => continue,
        };
        let after: usize = bars[pos + 1..]
            .iter()
            .filter_map(|id| spec.node(id))
            .map(|node| {
                if node.kind == "papan" {
                    0
                } else {
                    node.tinggi.unwrap_or(1)
                }
            })
            .sum();
        let h = if node.kind == "papan" {
            top_h.saturating_sub(y).saturating_sub(after)
        } else {
            node.tinggi.unwrap_or(1).min(top_h.saturating_sub(y))
        };
        layout.chrome.push((
            id.clone(),
            Rect {
                x: 0,
                y,
                w: width,
                h,
            },
        ));
        if node.kind == "papan" {
            layout.papan = Some(Rect {
                x: 0,
                y,
                w: width,
                h,
            });
        }
        y = y.saturating_add(h);
    }
    let mut sy = height.saturating_sub(status_h);
    for id in status {
        let node_h = spec
            .node(&id)
            .map(|node| node.tinggi.unwrap_or(1))
            .unwrap_or(1);
        layout.chrome.push((
            id,
            Rect {
                x: 0,
                y: sy,
                w: width,
                h: node_h,
            },
        ));
        sy = sy.saturating_add(node_h);
    }

    if let Some(papan_rect) = layout.papan {
        if let Some(papan_node) = spec
            .nodes
            .iter()
            .find(|node| node.kind == "papan" && node.pada.is_none())
            .or_else(|| spec.nodes.iter().find(|node| node.kind == "papan"))
        {
            layout.grid = grid_rects(spec, papan_node, papan_rect);
        }
    }
    layout
}

fn grid_rects(spec: &Spec, papan: &Node, rect: Rect) -> Vec<(String, Rect)> {
    let kids = spec.children(&papan.id);
    if kids.is_empty() || rect.w == 0 || rect.h == 0 {
        return Vec::new();
    }
    let default_cols = [Size::Fill(1.0)];
    let default_rows = [Size::Fill(1.0)];
    let cols = if papan.kolom.is_empty() {
        &default_cols[..]
    } else {
        &papan.kolom[..]
    };
    let rows = if papan.baris.is_empty() {
        &default_rows[..]
    } else {
        &papan.baris[..]
    };
    let gap = papan.celah;
    let ncols = cols.len();
    let nrows = rows.len();
    let gap_w = gap.saturating_mul(ncols.saturating_sub(1));
    let gap_h = gap.saturating_mul(nrows.saturating_sub(1));
    let col_w = resolve_sizes(cols, rect.w.saturating_sub(gap_w));
    let row_h = resolve_sizes(rows, rect.h.saturating_sub(gap_h));

    let mut xs = vec![0usize; ncols];
    let mut ys = vec![0usize; nrows];
    let mut acc = rect.x;
    for (i, value) in col_w.iter().enumerate() {
        xs[i] = acc;
        acc = acc.saturating_add(*value).saturating_add(gap);
    }
    acc = rect.y;
    for (i, value) in row_h.iter().enumerate() {
        ys[i] = acc;
        acc = acc.saturating_add(*value).saturating_add(gap);
    }

    let mut out = Vec::new();
    for (i, id) in kids.iter().enumerate() {
        let node = match spec.node(id) {
            Some(node) => node,
            None => continue,
        };
        let (kolom, baris) = node
            .pada
            .unwrap_or(((i % ncols) + 1, (i / ncols).max(0) + 1));
        let c0 = kolom.saturating_sub(1).min(ncols.saturating_sub(1));
        let r0 = baris.saturating_sub(1).min(nrows.saturating_sub(1));
        let colspan = node.rentangkolkolom.max(1).min(ncols - c0);
        let rowspan = node.rentangbaris.max(1).min(nrows - r0);
        let mut w = 0usize;
        for k in 0..colspan {
            w = w.saturating_add(col_w[c0 + k]);
        }
        if colspan > 1 {
            w = w.saturating_add(gap.saturating_mul(colspan - 1));
        }
        let mut h = 0usize;
        for k in 0..rowspan {
            h = h.saturating_add(row_h[r0 + k]);
        }
        if rowspan > 1 {
            h = h.saturating_add(gap.saturating_mul(rowspan - 1));
        }
        out.push((
            id.clone(),
            Rect {
                x: xs[c0],
                y: ys[r0],
                w,
                h,
            },
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Cell grid + ANSI / plain output
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    fg: Rgb,
    bg: Rgb,
    bold: bool,
}

struct Canvas {
    w: usize,
    h: usize,
    cells: Vec<Cell>,
}

impl Canvas {
    fn new(w: usize, h: usize, bg: Rgb) -> Self {
        Canvas {
            w,
            h,
            cells: vec![
                Cell {
                    ch: ' ',
                    fg: INK,
                    bg,
                    bold: false,
                };
                w.saturating_mul(h)
            ],
        }
    }

    fn set(&mut self, x: usize, y: usize, ch: char, fg: Rgb, bg: Rgb, bold: bool) {
        if x < self.w && y < self.h {
            let idx = y * self.w + x;
            if let Some(cell) = self.cells.get_mut(idx) {
                *cell = Cell { ch, fg, bg, bold };
            }
        }
    }

    fn fill(&mut self, rect: Rect, bg: Rgb) {
        for y in rect.y..rect.y.saturating_add(rect.h).min(self.h) {
            for x in rect.x..rect.x.saturating_add(rect.w).min(self.w) {
                self.set(x, y, ' ', INK, bg, false);
            }
        }
    }

    fn to_plain(&self) -> String {
        let mut out = String::new();
        for y in 0..self.h {
            let mut line = String::new();
            for x in 0..self.w {
                if let Some(cell) = self.cells.get(y * self.w + x) {
                    line.push(cell.ch);
                }
            }
            out.push_str(line.trim_end());
            if y + 1 < self.h {
                out.push('\n');
            }
        }
        out
    }

    fn to_ansi(&self) -> String {
        let mut out = String::new();
        for y in 0..self.h {
            out.push_str(&format!("\x1b[{};1H", y + 1));
            let mut style: Option<(Rgb, Rgb, bool)> = None;
            for x in 0..self.w {
                let cell = match self.cells.get(y * self.w + x) {
                    Some(cell) => *cell,
                    None => continue,
                };
                let next = (cell.fg, cell.bg, cell.bold);
                if style != Some(next) {
                    out.push_str(&format!(
                        "\x1b[0m\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m{}",
                        cell.fg.0,
                        cell.fg.1,
                        cell.fg.2,
                        cell.bg.0,
                        cell.bg.1,
                        cell.bg.2,
                        if cell.bold { "\x1b[1m" } else { "" }
                    ));
                    style = Some(next);
                }
                out.push(cell.ch);
            }
            out.push_str("\x1b[0m");
        }
        out
    }
}

fn clip_text(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn put(
    canvas: &mut Canvas,
    x: usize,
    y: usize,
    text: &str,
    fg: Rgb,
    bg: Rgb,
    bold: bool,
) {
    for (i, ch) in text.chars().enumerate() {
        canvas.set(x.saturating_add(i), y, ch, fg, bg, bold);
    }
}

fn put_right(
    canvas: &mut Canvas,
    right: usize,
    y: usize,
    text: &str,
    fg: Rgb,
    bg: Rgb,
    bold: bool,
    max: usize,
) {
    let text = clip_text(text, max);
    let len = text.chars().count();
    let x = right.saturating_sub(len);
    put(canvas, x, y, &text, fg, bg, bold);
}

fn draw_box(
    canvas: &mut Canvas,
    rect: Rect,
    bg: Rgb,
    border: Rgb,
    title: &str,
    action: &str,
    accent: Rgb,
    muted: Rgb,
) -> Rect {
    if rect.w == 0 || rect.h == 0 {
        return rect;
    }
    canvas.fill(rect, bg);
    if rect.w < 2 || rect.h < 2 {
        if rect.h > 0 && rect.w > 0 {
            put(
                canvas,
                rect.x,
                rect.y,
                &clip_text(title, rect.w),
                accent,
                bg,
                true,
            );
        }
        return rect;
    }
    let x2 = rect.x + rect.w - 1;
    let y2 = rect.y + rect.h - 1;
    canvas.set(rect.x, rect.y, '┌', border, bg, false);
    canvas.set(x2, rect.y, '┐', border, bg, false);
    canvas.set(rect.x, y2, '└', border, bg, false);
    canvas.set(x2, y2, '┘', border, bg, false);
    for x in rect.x + 1..x2 {
        canvas.set(x, rect.y, '─', border, bg, false);
        canvas.set(x, y2, '─', border, bg, false);
    }
    for y in rect.y + 1..y2 {
        canvas.set(rect.x, y, '│', border, bg, false);
        canvas.set(x2, y, '│', border, bg, false);
    }
    let action_label = if action.is_empty() {
        String::new()
    } else {
        format!("[{}]", action)
    };
    let action_w = action_label.chars().count();
    let label = format!(" {} ", title);
    let label_w = label.chars().count();
    let available = rect.w.saturating_sub(4);
    // Judul lebih penting daripada tombol aksi: pada panel sempit, buang
    // label aksi agar judul panel tetap terbaca utuh.
    let show_action = action_w > 0 && label_w + action_w + 2 <= available;
    let title_max = available.saturating_sub(if show_action { action_w + 1 } else { 0 });
    if title_max > 0 {
        put(
            canvas,
            rect.x + 1,
            rect.y,
            &clip_text(&label, title_max),
            accent,
            bg,
            true,
        );
    }
    if show_action {
        put_right(
            canvas,
            x2,
            rect.y,
            &action_label,
            muted,
            bg,
            false,
            rect.w.saturating_sub(3),
        );
    }
    Rect {
        x: rect.x + 1,
        y: rect.y + 1,
        w: rect.w - 2,
        h: rect.h - 2,
    }
}

struct Sink<'a> {
    canvas: &'a mut Canvas,
    x: usize,
    y: usize,
    w: usize,
    bottom: usize,
    bg: Rgb,
}

impl<'a> Sink<'a> {
    fn new(canvas: &'a mut Canvas, body: Rect, bg: Rgb) -> Self {
        let (x, w) = if body.w > 2 {
            (body.x + 1, body.w - 2)
        } else {
            (body.x, body.w)
        };
        Sink {
            canvas,
            x,
            y: body.y,
            w,
            bottom: body.y.saturating_add(body.h),
            bg,
        }
    }

    fn remaining(&self) -> usize {
        self.bottom.saturating_sub(self.y)
    }

    fn line(&mut self, text: &str, fg: Rgb, bold: bool) {
        if self.remaining() == 0 || self.w == 0 {
            return;
        }
        let clipped = clip_text(text, self.w);
        put(self.canvas, self.x, self.y, &clipped, fg, self.bg, bold);
        self.y += 1;
    }

    fn blank(&mut self) {
        self.line("", INK, false);
    }

    fn separator(&mut self, colour: Rgb) {
        if self.w > 0 {
            self.line(&"─".repeat(self.w), colour, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Application state and commands
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct GraphView {
    name: String,
    nodes: Vec<String>,
    edges: Vec<(String, String)>,
}

struct CommandNames {
    jalankan: String,
    contoh: String,
    bersihkan: String,
    bantuan: String,
    sunting: String,
    keluar: String,
    akhir: String,
    tampilan: String,
}

impl CommandNames {
    fn new() -> Self {
        CommandNames {
            jalankan: "jalankan".to_string(),
            contoh: "contoh".to_string(),
            bersihkan: "bersihkan".to_string(),
            bantuan: "bantuan".to_string(),
            sunting: "sunting".to_string(),
            keluar: "keluar".to_string(),
            akhir: ":akhir".to_string(),
            tampilan: "tampilan".to_string(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Idle,
    Ok,
    Error,
    Info,
}

struct App {
    spec: Spec,
    commands: CommandNames,
    source: String,
    file: String,
    example: usize,
    graphs: Vec<GraphView>,
    graph_error: Option<String>,
    output: String,
    output_error: bool,
    error_line: Option<usize>,
    notice: Option<String>,
    status: String,
    status_kind: StatusKind,
    last_command: String,
    view: usize,
    help: bool,
    help_lines: Vec<String>,
}

impl App {
    fn new(spec: Spec) -> Self {
        let commands = CommandNames::new();
        let (_, file, source) = EXAMPLES[0];
        let help_lines = spec.root().bantuan.clone();
        let mut app = App {
            spec,
            commands,
            source: source.to_string(),
            file: file.to_string(),
            example: 0,
            graphs: Vec::new(),
            graph_error: None,
            output: String::new(),
            output_error: false,
            error_line: None,
            notice: None,
            status: "siap · bantuan".to_string(),
            status_kind: StatusKind::Idle,
            last_command: String::new(),
            view: 0,
            help: false,
            help_lines,
        };
        app.refresh_graphs();
        app
    }

    fn refresh_graphs(&mut self) {
        match interp::graphs(&self.source) {
            Ok(graphs) => {
                self.graphs = graphs
                    .iter()
                    .map(|graph| GraphView {
                        name: graph.name.clone(),
                        nodes: graph.nodes.clone(),
                        edges: graph.edges.clone(),
                    })
                    .collect();
                self.graph_error = None;
            }
            Err(error) => {
                self.graphs.clear();
                self.graph_error = Some(error.to_string());
            }
        }
    }

    fn example_name(&self) -> Option<&'static str> {
        EXAMPLES.get(self.example).map(|entry| entry.0)
    }

    fn load_example(&mut self, index: usize) {
        let (name, file, source) = EXAMPLES[index];
        self.source = source.to_string();
        self.file = file.to_string();
        self.example = index;
        self.output.clear();
        self.output_error = false;
        self.error_line = None;
        self.help = false;
        self.notice = Some(format!(
            "contoh {}: {} dimuat. ketik jalankan untuk eksekusi.",
            index + 1,
            name
        ));
        self.status = format!("contoh {} dimuat · {}", index + 1, name);
        self.status_kind = StatusKind::Info;
        self.refresh_graphs();
    }

    fn run_source(&mut self) {
        self.help = false;
        self.notice = None;
        match interp::run(&self.source) {
            Ok(output) => {
                let empty = output.trim().is_empty();
                self.output = output;
                self.output_error = false;
                self.error_line = None;
                if empty {
                    self.notice = Some(
                        "tidak ada keluaran — tambahkan cetak ... di sumber.".to_string(),
                    );
                    self.status = "ok · keluaran kosong".to_string();
                } else {
                    let lines = self.output.lines().count();
                    self.status = format!("ok · {} baris keluaran", lines);
                }
                self.status_kind = StatusKind::Ok;
            }
            Err(error) => {
                self.error_line = Some(error.line);
                self.output = error.to_string();
                self.output_error = true;
                self.status = format!("galat bahasa · baris {}", error.line);
                self.status_kind = StatusKind::Error;
            }
        }
    }

    fn clear_log(&mut self) {
        self.output.clear();
        self.output_error = false;
        self.error_line = None;
        self.help = false;
        self.notice = Some("log dibersihkan.".to_string());
        self.status = "log dibersihkan".to_string();
        self.status_kind = StatusKind::Info;
    }

    fn show_help(&mut self) {
        self.help = true;
        self.status = "bantuan · :akhir mengakhiri sunting".to_string();
        self.status_kind = StatusKind::Info;
    }

    fn toggle_view(&mut self) {
        self.view = (self.view + 1) % 2;
        self.help = false;
        self.status = if self.view == 0 {
            "tampilan: peta graf".to_string()
        } else {
            "tampilan: data graf".to_string()
        };
        self.status_kind = StatusKind::Info;
    }

    fn unknown(&mut self, verb: &str) {
        self.help = false;
        self.notice = Some(format!(
            "perintah tak dikenal '{}'. ketik bantuan untuk daftar perintah.",
            verb
        ));
        self.status = format!("perintah tak dikenal · {}", verb);
        self.status_kind = StatusKind::Error;
    }

    fn edit_source(&mut self, reader: &mut impl BufRead, ansi: bool) {
        self.help = false;
        if ansi {
            print!(
                "\r\n\x1b[38;2;127;224;195mSUNTING SUMBER\x1b[0m — akhiri dengan {}\r\n",
                self.commands.akhir
            );
        } else {
            println!();
            println!(
                "SUNTING SUMBER — akhiri dengan {}",
                self.commands.akhir
            );
        }
        let _ = io::stdout().flush();
        let mut lines: Vec<String> = Vec::new();
        loop {
            if ansi {
                print!(
                    "\x1b[38;2;242;166;90msunting {}>\x1b[0m ",
                    lines.len() + 1
                );
            } else {
                print!("sunting {}> ", lines.len() + 1);
            }
            let _ = io::stdout().flush();
            let mut buffer = String::new();
            match reader.read_line(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            let line = buffer
                .trim_end_matches(|ch| ch == '\r' || ch == '\n')
                .to_string();
            if line.trim() == self.commands.akhir {
                break;
            }
            lines.push(line);
        }
        if lines.is_empty() {
            self.notice = Some("sunting dibatalkan: tidak ada baris baru.".to_string());
            self.status = "sunting kosong".to_string();
            self.status_kind = StatusKind::Info;
            return;
        }
        self.source = lines.join("\n");
        self.file = "suntingan.fth".to_string();
        self.example = usize::MAX;
        self.output.clear();
        self.output_error = false;
        self.error_line = None;
        self.help = false;
        self.notice = Some(format!(
            "sunting selesai: {} baris. ketik jalankan untuk eksekusi.",
            lines.len()
        ));
        self.status = format!("sunting selesai · {} baris", lines.len());
        self.status_kind = StatusKind::Ok;
        self.refresh_graphs();
    }

    fn handle(&mut self, raw: &str, reader: &mut impl BufRead, ansi: bool) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let verb = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim().to_string();
        self.last_command = trimmed.to_string();

        let jalankan = self.commands.jalankan.clone();
        let contoh = self.commands.contoh.clone();
        let bersihkan = self.commands.bersihkan.clone();
        let bantuan = self.commands.bantuan.clone();
        let sunting = self.commands.sunting.clone();
        let keluar = self.commands.keluar.clone();
        let tampilan = self.commands.tampilan.clone();

        if verb == keluar {
            return false;
        }
        if verb == jalankan {
            self.run_source();
        } else if verb == contoh {
            let arg = rest.split_whitespace().next().unwrap_or("");
            if arg.is_empty() {
                self.help = false;
                self.notice = Some(
                    "contoh: 1 keluarga · 2 sosial · 3 siklus · 4 berkas. contoh N memuat ke SUMBER."
                        .to_string(),
                );
                self.status = "contoh tersedia · 1..4".to_string();
                self.status_kind = StatusKind::Info;
            } else {
                match arg.parse::<usize>() {
                    Ok(index) if index >= 1 && index <= EXAMPLES.len() => {
                        self.load_example(index - 1);
                    }
                    _ => {
                        self.help = false;
                        self.notice = Some(format!(
                            "contoh '{}' tidak ada; pilih 1..{}.",
                            arg,
                            EXAMPLES.len()
                        ));
                        self.status = "contoh tidak dikenal".to_string();
                        self.status_kind = StatusKind::Error;
                    }
                }
            }
        } else if verb == bersihkan {
            self.clear_log();
        } else if verb == bantuan {
            self.show_help();
        } else if verb == sunting {
            self.edit_source(reader, ansi);
        } else if verb == tampilan {
            self.toggle_view();
        } else {
            self.unknown(verb);
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn render_frame(spec: &Spec, app: &App, width: usize, height: usize) -> Canvas {
    let root = spec.root();
    let root_bg = root.latar.unwrap_or(Rgb(4, 18, 28));
    let mut canvas = Canvas::new(width, height, root_bg);
    let layout = compute_layout(spec, width, height);

    for (id, rect) in &layout.chrome {
        if let Some(node) = spec.node(id) {
            if node.kind == "papan" {
                let bg = node.latar.unwrap_or(root_bg);
                canvas.fill(*rect, bg);
            } else {
                draw_chrome(&mut canvas, *rect, node, app);
            }
        }
    }

    for (id, rect) in &layout.grid {
        if let Some(node) = spec.node(id) {
            let body = draw_panel(&mut canvas, *rect, node, root_bg);
            match node.kind.as_str() {
                "katalog" => draw_catalog(&mut canvas, body, node, app),
                "penyunting" => draw_editor(&mut canvas, body, node, app),
                "atlas" => draw_atlas(&mut canvas, body, node, app),
                "log" => draw_log(&mut canvas, body, node, app),
                _ => {}
            }
        }
    }

    if app.help {
        if let Some(papan) = layout.papan {
            draw_help(&mut canvas, papan, app);
        }
    }
    canvas
}

fn draw_chrome(canvas: &mut Canvas, rect: Rect, node: &Node, app: &App) {
    if rect.w == 0 || rect.h == 0 {
        return;
    }
    let bg = node.latar.unwrap_or(Rgb(8, 30, 43));
    let ink = node.tinta.unwrap_or(INK);
    let muted = mix(ink, bg, 0.55);
    canvas.fill(rect, bg);
    match node.kind.as_str() {
        "bilahjudul" => {
            let glyph = node.glif.as_deref().unwrap_or("");
            let title = node.judul.as_deref().unwrap_or("FATHOM ATLAS");
            let left = if glyph.is_empty() {
                title.to_string()
            } else {
                format!("{} {}", glyph, title)
            };
            let right = node.aksi.as_deref().unwrap_or("");
            let right_w = right.chars().count();
            let max = rect.w.saturating_sub(right_w + 3);
            put(
                canvas,
                rect.x + 1,
                rect.y,
                &clip_text(&left, max),
                ACCENT,
                bg,
                true,
            );
            put_right(
                canvas,
                rect.x + rect.w.saturating_sub(1),
                rect.y,
                right,
                muted,
                bg,
                false,
                rect.w,
            );
        }
        "bilahberkas" => {
            let node_count: usize = app.graphs.iter().map(|graph| graph.nodes.len()).sum();
            let lines = app.source.lines().count();
            let right = format!("{} baris · {} simpul", lines, node_count);
            let right_w = right.chars().count();
            let glyph = node.glif.as_deref().unwrap_or("▤");
            let left = match app.example_name() {
                Some(name) => format!(
                    "{} {}  · contoh {}/{} {}",
                    glyph,
                    app.file,
                    app.example + 1,
                    EXAMPLES.len(),
                    name
                ),
                None => format!("{} {}  · suntingan lokal", glyph, app.file),
            };
            let max = rect.w.saturating_sub(right_w + 3);
            put(
                canvas,
                rect.x + 1,
                rect.y,
                &clip_text(&left, max),
                ink,
                bg,
                false,
            );
            put_right(
                canvas,
                rect.x + rect.w.saturating_sub(1),
                rect.y,
                &right,
                muted,
                bg,
                false,
                rect.w,
            );
        }
        "bilahalamat" => {
            let glyph = node.glif.as_deref().unwrap_or("⌂");
            let prefix = node.alamat.as_deref().unwrap_or("fathom://atlas/");
            let right = node.aksi.as_deref().unwrap_or("");
            let right_w = right.chars().count();
            let left = format!("{} {}{}", glyph, prefix, app.file);
            let max = rect.w.saturating_sub(right_w + 3);
            put(
                canvas,
                rect.x + 1,
                rect.y,
                &clip_text(&left, max),
                MINT,
                bg,
                false,
            );
            put_right(
                canvas,
                rect.x + rect.w.saturating_sub(1),
                rect.y,
                right,
                muted,
                bg,
                false,
                rect.w,
            );
        }
        "bilahstatus" => {
            let (dot, colour) = match app.status_kind {
                StatusKind::Idle => ("●", muted),
                StatusKind::Ok => ("✓", MINT),
                StatusKind::Error => ("✗", WARN),
                StatusKind::Info => ("▸", ACCENT),
            };
            let left = format!("{} {}", dot, app.status);
            put(
                canvas,
                rect.x + 1,
                rect.y,
                &clip_text(&left, rect.w / 2),
                colour,
                bg,
                true,
            );
            let right = format!(
                "{}×{} · {}",
                rect.w,
                rect.y + rect.h,
                node.judul.as_deref().unwrap_or("fthui")
            );
            let right_w = right.chars().count();
            put_right(
                canvas,
                rect.x + rect.w.saturating_sub(1),
                rect.y,
                &right,
                muted,
                bg,
                false,
                rect.w,
            );
            let hint = format!(
                "{} · {} N · {} · {} · {} · {}",
                app.commands.jalankan,
                app.commands.contoh,
                app.commands.bersihkan,
                app.commands.bantuan,
                app.commands.sunting,
                app.commands.keluar
            );
            let left_w = left.chars().count();
            let max_hint = rect.w.saturating_sub(left_w + right_w + 6);
            let hint = clip_text(&hint, max_hint);
            let hint_w = hint.chars().count();
            let start = rect.x.saturating_add(left_w + 4);
            if hint_w > 0 && start + hint_w <= rect.x + rect.w - right_w - 2 {
                put(canvas, start, rect.y, &hint, mix(ink, bg, 0.7), bg, false);
            }
        }
        _ => {
            draw_panel(canvas, rect, node, bg);
        }
    }
}

fn draw_panel(canvas: &mut Canvas, rect: Rect, node: &Node, fallback_bg: Rgb) -> Rect {
    let bg = node.latar.unwrap_or(fallback_bg);
    let ink = node.tinta.unwrap_or(INK);
    let border = mix(ink, bg, 0.6);
    let muted = mix(ink, bg, 0.5);
    let default_title = node.kind.to_uppercase();
    let title_text = node.judul.as_deref().unwrap_or(&default_title);
    let title = match node.glif.as_deref() {
        Some(glyph) if !glyph.is_empty() => format!("{} {}", glyph, title_text),
        _ => title_text.to_string(),
    };
    draw_box(
        canvas,
        rect,
        bg,
        border,
        &title,
        node.aksi.as_deref().unwrap_or(""),
        ACCENT,
        muted,
    )
}

fn draw_catalog(canvas: &mut Canvas, body: Rect, node: &Node, app: &App) {
    let bg = node.latar.unwrap_or(Rgb(7, 30, 44));
    let ink = node.tinta.unwrap_or(INK);
    let muted = mix(ink, bg, 0.55);
    let border = mix(ink, bg, 0.6);
    let mut sink = Sink::new(canvas, body, bg);

    sink.line("CONTOH", ACCENT, true);
    for (index, (name, _, _)) in EXAMPLES.iter().enumerate() {
        let active = index == app.example;
        let marker = if active { "▸" } else { " " };
        sink.line(
            &format!("{} {}  {}", marker, index + 1, name),
            if active { ACCENT } else { ink },
            active,
        );
    }
    sink.blank();
    sink.line("GRAF DI SUMBER", ACCENT, true);
    if let Some(error) = &app.graph_error {
        sink.line("⚠ sumber belum bisa diurai", WARN, true);
        sink.line(error, WARN, false);
    } else if app.graphs.is_empty() {
        sink.line("(belum ada graf)", muted, false);
    } else {
        for graph in app.graphs.iter().take(4) {
            sink.line(&format!("◇ {}", graph.name), MINT, true);
            sink.line(
                &format!("  {} simpul · {} sisi", graph.nodes.len(), graph.edges.len()),
                muted,
                false,
            );
        }
    }
    sink.blank();
    sink.line("LEGENDA", ACCENT, true);
    sink.line("◇ simpul   → sisi", muted, false);
    sink.line("▸ contoh aktif", muted, false);
    if sink.remaining() > 2 {
        sink.blank();
        sink.line("CEPAT", ACCENT, true);
        sink.line("graf g { a -> b }", MINT, false);
        sink.line("jelajahi dari a kedalaman 2", muted, false);
        sink.line("jalur dari a ke b", muted, false);
    }
    if sink.remaining() > 1 {
        sink.separator(border);
        sink.line("BFS = jelajahi · DFS = jalur", muted, false);
    }
}

fn draw_editor(canvas: &mut Canvas, body: Rect, node: &Node, app: &App) {
    let bg = node.latar.unwrap_or(Rgb(6, 26, 38));
    let ink = node.tinta.unwrap_or(INK);
    let muted = mix(ink, bg, 0.55);
    let mut sink = Sink::new(canvas, body, bg);
    let lines: Vec<&str> = app.source.lines().collect();
    if lines.is_empty() {
        sink.line("(kosong — ketik sunting)", muted, false);
        return;
    }
    let reserve = if lines.len() > body.h && body.h > 0 {
        1usize
    } else {
        0
    };
    let limit = body.h.saturating_sub(reserve).max(1);
    let start = match app.error_line {
        Some(line) if line > limit => line.saturating_sub(limit / 2).min(lines.len()),
        _ => 0,
    }
    .min(lines.len().saturating_sub(limit));
    for (offset, text) in lines.iter().skip(start).take(limit).enumerate() {
        let number = start + offset + 1;
        let is_error = app.error_line == Some(number);
        let prefix = format!("{:>3} ", number);
        let expanded = text.replace('\t', "    ");
        let content = format!("{}{}", prefix, expanded);
        sink.line(
            &content,
            if is_error { WARN } else { ink },
            is_error,
        );
    }
    if reserve > 0 {
        let rest = lines.len().saturating_sub(start + limit);
        sink.line(
            &format!("… {} baris lagi · bantuan untuk perintah", rest),
            muted,
            false,
        );
    }
}

fn draw_atlas(canvas: &mut Canvas, body: Rect, node: &Node, app: &App) {
    let bg = node.latar.unwrap_or(Rgb(7, 30, 44));
    let ink = node.tinta.unwrap_or(INK);
    let muted = mix(ink, bg, 0.55);
    let mut sink = Sink::new(canvas, body, bg);
    if let Some(error) = &app.graph_error {
        sink.line("⚠ sumber belum bisa diurai", WARN, true);
        sink.line(error, WARN, false);
        return;
    }
    if app.graphs.is_empty() {
        sink.line("(peta kosong)", muted, false);
        sink.line("muat contoh lalu jalankan.", muted, false);
        return;
    }
    if app.view == 0 {
        for graph in &app.graphs {
            if sink.remaining() < 2 {
                break;
            }
            sink.line(&format!("◇ {}", graph.name), MINT, true);
            let mut shown = 0usize;
            for (from, to) in &graph.edges {
                if sink.remaining() < 2 {
                    break;
                }
                sink.line(&format!("  {} → {}", from, to), ink, false);
                shown += 1;
            }
            if shown < graph.edges.len() && sink.remaining() > 0 {
                sink.line(
                    &format!("  … {} sisi lagi", graph.edges.len() - shown),
                    muted,
                    false,
                );
            }
            sink.blank();
        }
    } else {
        for graph in &app.graphs {
            if sink.remaining() < 3 {
                break;
            }
            sink.line(&format!("◇ {}", graph.name), MINT, true);
            sink.line(
                &format!(
                    "  {} simpul · {} sisi",
                    graph.nodes.len(),
                    graph.edges.len()
                ),
                ink,
                false,
            );
            sink.line(&format!("  {}", graph.nodes.join(", ")), muted, false);
            sink.blank();
        }
    }
}

fn draw_log(canvas: &mut Canvas, body: Rect, node: &Node, app: &App) {
    let bg = node.latar.unwrap_or(Rgb(5, 23, 34));
    let ink = node.tinta.unwrap_or(INK);
    let muted = mix(ink, bg, 0.55);
    let mut sink = Sink::new(canvas, body, bg);
    if app.output_error {
        sink.line("✗ galat bahasa", WARN, true);
        for line in app.output.lines() {
            sink.line(line, WARN, false);
        }
    } else if !app.output.is_empty() {
        let lines: Vec<&str> = app.output.lines().collect();
        let available = sink.remaining();
        if lines.len() <= available {
            for line in &lines {
                sink.line(line, ink, false);
            }
        } else {
            // Tampilkan awal dan akhir keluaran sekaligus; bagian tengah
            // diringkas agar ringkasan dan rute terakhir tetap terlihat.
            let side = available.saturating_sub(1) / 2;
            let head = side.max(1).min(lines.len());
            let tail = available.saturating_sub(1 + head).min(lines.len() - head);
            for line in lines.iter().take(head) {
                sink.line(line, ink, false);
            }
            sink.line(
                &format!("… {} baris di tengah", lines.len() - head - tail),
                muted,
                false,
            );
            for line in lines.iter().skip(lines.len() - tail) {
                sink.line(line, ink, false);
            }
        }
    } else if let Some(notice) = &app.notice {
        sink.line("◇ catatan", ACCENT, true);
        for line in notice.lines() {
            sink.line(line, ink, false);
        }
    } else {
        sink.line("KELUARAN", ACCENT, true);
        sink.line("jalankan untuk mengeksekusi SUMBER.", muted, false);
        sink.line("contoh 2 memuat jaringan sosial.", muted, false);
        sink.line("bantuan untuk daftar perintah.", muted, false);
    }
    if sink.remaining() > 1 && !app.last_command.is_empty() {
        sink.blank();
        sink.line(&format!("terakhir: {}", app.last_command), muted, false);
    }
}

fn draw_help(canvas: &mut Canvas, rect: Rect, app: &App) {
    if rect.w < 8 || rect.h < 6 {
        return;
    }
    let border = mix(ACCENT, HELP_BG, 0.45);
    let body = draw_box(
        canvas,
        rect,
        HELP_BG,
        border,
        "BANTUAN · perintah baris",
        "keluar",
        ACCENT,
        MUTED,
    );
    let mut sink = Sink::new(canvas, body, HELP_BG);
    if app.help_lines.is_empty() {
        sink.line("BANTUAN", MINT, true);
        sink.line("dokumen fthui tidak mendeklarasikan bantuan.", MUTED, false);
        return;
    }
    for (index, line) in app.help_lines.iter().enumerate() {
        if index == 0 {
            sink.line(line, MINT, true);
        } else {
            sink.line(line, if line.starts_with("Ket") { MUTED } else { INK }, false);
        }
    }
    if sink.remaining() > 1 {
        sink.blank();
        sink.line(
            "sunting: akhiri dengan :akhir · tampilan: peta/data",
            MUTED,
            false,
        );
    }
}

// ---------------------------------------------------------------------------
// Terminal sizing and entry points
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn terminal_size() -> Option<(usize, usize)> {
    #[repr(C)]
    struct WinSize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }
    extern "C" {
        fn ioctl(fd: i32, request: std::os::raw::c_ulong, ...) -> i32;
    }
    #[cfg(target_os = "macos")]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x4008_7468;
    #[cfg(not(target_os = "macos"))]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x5413;
    let mut size = WinSize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe { ioctl(1, TIOCGWINSZ, &mut size as *mut WinSize) };
    if rc == 0 && size.ws_col > 0 && size.ws_row > 0 {
        Some((size.ws_col as usize, size.ws_row as usize))
    } else {
        None
    }
}

#[cfg(not(unix))]
fn terminal_size() -> Option<(usize, usize)> {
    None
}

fn env_size() -> Option<(usize, usize)> {
    let w = env::var("COLUMNS").ok()?.parse::<usize>().ok()?;
    let h = env::var("LINES").ok()?.parse::<usize>().ok()?;
    if w >= 20 && h >= 6 {
        Some((w, h))
    } else {
        None
    }
}

fn detect_size() -> (usize, usize) {
    terminal_size().or_else(env_size).unwrap_or((100, 32))
}

fn parse_dim(args: &[String], index: usize, flag: &str) -> Result<usize, String> {
    let raw = args
        .get(index)
        .ok_or_else(|| format!("{} membutuhkan angka", flag))?;
    let value = raw
        .parse::<usize>()
        .map_err(|_| format!("{} harus bilangan bulat positif", flag))?;
    if value == 0 {
        return Err(format!("{} harus lebih besar dari 0", flag));
    }
    Ok(value)
}

fn ui_usage() {
    println!("penggunaan: fathom ui [--dump|--check|--summary] [--ui BERKAS] [--width N] [--height N]");
    println!("  masuk peramban terminal Fathom (bawaan bila tanpa perintah)");
    println!("  --dump        cetak satu bingkai teks murni tanpa ANSI");
    println!("  --check       periksa dokumen fthui lalu keluar (0 sah, 1 galat)");
    println!("  --summary     cetak ringkasan dokumen fthui lalu keluar");
    println!("  --ui BERKAS   muat dokumen antarmuka fthui lain (bawaan 终端界面.fthui)");
}

pub fn run(args: &[String]) -> i32 {
    let mut dump = false;
    let mut check = false;
    let mut summary = false;
    let mut width: Option<usize> = None;
    let mut height: Option<usize> = None;
    let mut ui_path: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--dump" => dump = true,
            "--check" => check = true,
            "--summary" => summary = true,
            "--ui" => match args.get(i + 1) {
                Some(path) => {
                    ui_path = Some(path.clone());
                    i += 1;
                }
                None => {
                    eprintln!("Fathom ui error: --ui membutuhkan jalur");
                    return 1;
                }
            },
            "--width" | "-w" => match parse_dim(args, i + 1, "--width") {
                Ok(value) => {
                    width = Some(value.clamp(40, 240));
                    i += 1;
                }
                Err(message) => {
                    eprintln!("Fathom error [line 1]: {}", message);
                    return 1;
                }
            },
            "--height" => match parse_dim(args, i + 1, "--height") {
                Ok(value) => {
                    height = Some(value.clamp(12, 120));
                    i += 1;
                }
                Err(message) => {
                    eprintln!("Fathom error [line 1]: {}", message);
                    return 1;
                }
            },
            "--help" | "-h" => {
                ui_usage();
                return 0;
            }
            other => {
                eprintln!("Fathom error [line 1]: argumen ui tak dikenal '{}'", other);
                ui_usage();
                return 1;
            }
        }
        i += 1;
    }

    let ui_path = ui_path
        .or_else(|| env::var("FATHOM_UI").ok())
        .or_else(|| crate::ui_lang::discover("浏览器/界面文档/终端界面.fthui"))
        .or_else(|| crate::ui_lang::discover("界面文档/终端界面.fthui"))
        .or_else(|| crate::ui_lang::discover("../界面文档/终端界面.fthui"));
    let document = match crate::ui_lang::load(
        ui_path.as_deref(),
        DEFAULT_UI,
        "浏览器/界面文档/终端界面.fthui",
    ) {
        Ok(document) => document,
        Err(error) => {
            eprintln!("{}", error);
            return 1;
        }
    };
    if check {
        println!(
            "dokumen fthui sah: {} · {} simpul · {} peran",
            document.name,
            document.node_count(),
            document.roles().len()
        );
        return 0;
    }
    if summary {
        print!("{}", summary_text(&document));
        let _ = io::stdout().flush();
        return 0;
    }
    let spec = Spec::from_document(from_ui(&document.root));

    if dump {
        let width = width.unwrap_or(100).clamp(40, 240);
        let height = height.unwrap_or(32).clamp(12, 120);
        let app = App::new(spec);
        let canvas = render_frame(&app.spec, &app, width, height);
        print!("{}", canvas.to_plain());
        println!();
        let _ = io::stdout().flush();
        return 0;
    }
    interactive(spec, width, height)
}

fn interactive(spec: Spec, width: Option<usize>, height: Option<usize>) -> i32 {
    let mut app = App::new(spec);
    let ansi = io::stdout().is_terminal();
    let (mut cols, mut rows) = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => {
            let (_, h) = detect_size();
            (w, h)
        }
        (None, Some(h)) => {
            let (w, _) = detect_size();
            (w, h)
        }
        (None, None) => detect_size(),
    };
    cols = cols.clamp(40, 240);
    rows = rows.clamp(12, 120);
    let frame_h = if ansi { rows.saturating_sub(1).max(8) } else { rows };

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    loop {
        let canvas = render_frame(&app.spec, &app, cols, frame_h);
        if ansi {
            print!("\x1b[2J\x1b[H{}", canvas.to_ansi());
            print!(
                "\x1b[{};1H\x1b[2K\x1b[38;2;242;166;90m fathom> \x1b[0m",
                frame_h + 1
            );
        } else {
            print!("\n{}\nfathom> ", canvas.to_plain());
        }
        let _ = io::stdout().flush();
        let mut buffer = String::new();
        match reader.read_line(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if !app.handle(&buffer, &mut reader, ansi) {
            break;
        }
    }
    if ansi {
        print!("\x1b[0m\n");
    } else {
        println!("\nSampai jumpa.");
    }
    let _ = io::stdout().flush();
    0
}
