//! Peramban grafis swagambar untuk Fathom.
//!
//! Seluruh layar dilukis oleh `crate::gfx` ke dalam framebuffer RGBA: panel
//! bersudut bulat, tombol, talang nomor baris, daftar, bilah status dan teks.
//! Tidak ada HTML/CSS/JS dan tidak ada WebView; satu-satunya ketergantungan
//! eksternal adalah rasterizer font sistem yang mengubah glif menjadi piksel.
//!
//! Tata letak, judul panel, tombol, warna dan kisi semuanya berasal dari
//! dokumen `fthui` (bawaan `界面文档/图形界面.fthui`); modul ini hanya menghitung
//! posisi piksel lalu memanggil `gfx` untuk menggambar.

use std::env;

use crate::gfx::{self, Canvas, Key};
use crate::ui_lang::{Document, NodeKind, Track, UiNode};
use super::{App, Spec, EXAMPLES, StatusKind};

const W: usize = 1100;
const H: usize = 720;
const DEFAULT_UI: &str = include_str!("../../界面文档/图形界面.fthui");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Edit,
    Help,
}

/// Titik masuk yang dipakai `main.rs`: `fathom browser` atau `fathom render ...`.
pub fn command(args: &[String]) -> i32 {
    let mut out: Option<String> = None;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut example: Option<usize> = None;
    let mut keys: Option<String> = None;
    let mut ui_path: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("peramban: --out membutuhkan jalur");
                    return 2;
                }
                out = Some(args[i].clone());
            }
            "--width" => {
                i += 1;
                width = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(W);
            }
            "--height" => {
                i += 1;
                height = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(H);
            }
            "--keys" | "-k" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("peramban: --keys membutuhkan string");
                    return 2;
                }
                keys = Some(args[i].clone());
            }
            "--example" | "-e" => {
                i += 1;
                example = args.get(i).and_then(|v| v.parse().ok());
            }
            "--ui" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("peramban: --ui membutuhkan jalur");
                    return 2;
                }
                ui_path = Some(args[i].clone());
            }
            "--help" | "-h" => {
                println!("penggunaan: fathom browser [--ui BERKAS] [--width N --height N]");
                println!("            fathom render --out frame.ppm [--ui BERKAS] [--width N --height N] [--example N] [--keys TEXT]");
                return 0;
            }
            other => {
                eprintln!("peramban: opsi tak dikenal {other}");
                return 2;
            }
        }
        i += 1;
    }

    let ui_path = ui_path
        .or_else(|| env::var("FATHOM_UI").ok())
        .or_else(|| crate::ui_lang::discover("浏览器/界面文档/图形界面.fthui"))
        .or_else(|| crate::ui_lang::discover("界面文档/图形界面.fthui"))
        .or_else(|| crate::ui_lang::discover("../界面文档/图形界面.fthui"));
    let document = match crate::ui_lang::load(
        ui_path.as_deref(),
        DEFAULT_UI,
        "浏览器/界面文档/图形界面.fthui",
    ) {
        Ok(document) => document,
        Err(error) => {
            eprintln!("{}", error);
            return 1;
        }
    };
    let default_width = document.root.lebar.unwrap_or(W);
    let default_height = document.root.tinggi.unwrap_or(H);
    if width == 0 {
        width = default_width;
    }
    if height == 0 {
        height = default_height;
    }
    let spec = Spec::from_document(super::from_ui(&document.root));
    let mut app = App::new(spec);
    if let Some(n) = example {
        let index = n.saturating_sub(1).min(EXAMPLES.len() - 1);
        app.load_example(index);
    }

    match out {
        Some(path) => {
            let mut canvas = Canvas::new(width.max(640), height.max(420));
            let (input, edit, mode, reload_requested) = match keys {
                Some(script) => feed(&script, &mut app),
                None => (String::new(), String::new(), Mode::Normal, false),
            };
            let document = if reload_requested {
                reload(&ui_path, &mut app)
            } else {
                document
            };
            paint(&mut canvas, &document, &app, &input, mode, &edit);
            match canvas.write_ppm(&path) {
                Ok(()) => {
                    println!("wrote {path} ({}x{})", canvas.w, canvas.h);
                    0
                }
                Err(error) => {
                    eprintln!("peramban: tidak dapat menulis {path}: {error}");
                    1
                }
            }
        }
        None => run_window(app, document, ui_path),
    }
}

/// Uraikan bahasa escape `--keys` yang dipakai tes dan demo berskrip.
fn unescape(script: &str) -> String {
    let mut out = String::new();
    let mut chars = script.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('b') => out.push('\u{8}'),
            Some('t') => out.push('\t'),
            Some('e') => out.push('\u{1b}'),
            Some('R') => {
                out.push('\u{16}');
            }
            Some('u') => {
                let mut code = String::new();
                let braced = chars.peek() == Some(&'{');
                if braced {
                    chars.next();
                    for c in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                        code.push(c);
                    }
                } else {
                    for _ in 0..4 {
                        if let Some(c) = chars.next() {
                            code.push(c);
                        }
                    }
                }
                if let Ok(value) = u32::from_str_radix(&code, 16) {
                    if let Some(c) = char::from_u32(value) {
                        out.push(c);
                    }
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Mainkan ulang urutan tombol: `\n` adalah Enter, `\b` adalah Backspace.
///
/// Mengembalikan keadaan akhir (baris masukan, buffer suntingan, mode) supaya
/// `render` dapat melukis bingkai yang sama dengan yang akan terlihat di jendela.
fn feed(script: &str, app: &mut App) -> (String, String, Mode, bool) {
    let mut input = String::new();
    let mut edit = String::new();
    let mut mode = Mode::Normal;
    let mut quit = false;
    let mut reload = false;
    let script = unescape(script);
    for ch in script.chars() {
        let key = match ch {
            '\n' => Key::Enter,
            '\u{8}' => Key::Backspace,
            '\u{1b}' => Key::Escape,
            '\t' => Key::Tab,
            '\u{16}' => Key::Reload,
            other => Key::Char(other),
        };
        if key == Key::Reload {
            reload = true;
            continue;
        }
        handle_key(key, app, &mut input, &mut edit, &mut mode, &mut quit);
        if quit {
            break;
        }
    }
    (input, edit, mode, reload)
}

fn run_window(mut app: App, document: Document, ui_path: Option<String>) -> i32 {
    let mut input = String::new();
    let mut edit = String::new();
    let mut mode = Mode::Normal;
    let mut quit = false;
    let title = format!(
        "{} — {}",
        document.root.judul.as_deref().unwrap_or("Fathom Atlas"),
        app.file
    );
    let width = document.root.lebar.unwrap_or(W);
    let height = document.root.tinggi.unwrap_or(H);
    let mut document = document;
    gfx::run_window(&title, width, height, |canvas, key| {
        if let Some(key) = key {
            if key == Key::Reload {
                document = reload(&ui_path, &mut app);
            } else {
                handle_key(key, &mut app, &mut input, &mut edit, &mut mode, &mut quit);
            }
        }
        paint(canvas, &document, &app, &input, mode, &edit);
        !quit
    })
}

/// Reload the interface document from disk without restarting the window.
fn reload(ui_path: &Option<String>, app: &mut App) -> Document {
    let found = ui_path
        .clone()
        .or_else(|| env::var("FATHOM_UI").ok())
        .or_else(|| crate::ui_lang::discover("浏览器/界面文档/图形界面.fthui"))
        .or_else(|| crate::ui_lang::discover("界面文档/图形界面.fthui"))
        .or_else(|| crate::ui_lang::discover("../界面文档/图形界面.fthui"));
    match crate::ui_lang::load(
        found.as_deref(),
        DEFAULT_UI,
        "浏览器/界面文档/图形界面.fthui",
    ) {
        Ok(document) => {
            app.status = format!("antarmuka dimuat ulang · {}", document.name);
            app.status_kind = StatusKind::Ok;
            document
        }
        Err(error) => {
            app.status = format!("muat ulang gagal: {}", error.message);
            app.status_kind = StatusKind::Error;
            crate::ui_lang::parse_named(DEFAULT_UI, "浏览器/界面文档/图形界面.fthui")
                .unwrap_or_else(|_| crate::ui_lang::parse_named(DEFAULT_UI, "bawaan").unwrap())
        }
    }
}

fn handle_key(
    key: Key,
    app: &mut App,
    input: &mut String,
    edit: &mut String,
    mode: &mut Mode,
    quit: &mut bool,
) {
    match *mode {
        Mode::Help => match key {
            Key::Escape | Key::Enter | Key::Quit => *mode = Mode::Normal,
            Key::Reload | Key::Char(_) | Key::Backspace | Key::Tab => {}
        },
        Mode::Edit => match key {
            Key::Escape => {
                app.source = edit.clone();
                app.file = "suntingan.fth".to_string();
                app.example = usize::MAX;
                app.output.clear();
                app.output_error = false;
                app.error_line = None;
                app.notice = Some(format!("sunting selesai: {} baris.", edit.lines().count()));
                app.status = format!("sunting selesai · {} baris", edit.lines().count());
                app.status_kind = StatusKind::Ok;
                app.refresh_graphs();
                *mode = Mode::Normal;
            }
            Key::Enter => edit.push('\n'),
            Key::Backspace => {
                edit.pop();
            }
            Key::Tab => edit.push_str("  "),
            Key::Char(ch) => edit.push(ch),
            Key::Quit => *quit = true,
            Key::Reload => {}
        },
        Mode::Normal => match key {
            Key::Quit => *quit = true,
            Key::Reload => {}
            Key::Escape => input.clear(),
            Key::Backspace => {
                input.pop();
            }
            Key::Enter => {
                let command = input.trim().to_string();
                input.clear();
                execute(&command, app, edit, mode, quit);
            }
            Key::Tab => input.push_str("  "),
            Key::Char(ch) => input.push(ch),
        },
    }
}

fn execute(command: &str, app: &mut App, edit: &mut String, mode: &mut Mode, quit: &mut bool) {
    let (name, rest) = match command.split_once(char::is_whitespace) {
        Some((name, rest)) => (name, rest.trim()),
        None => (command, ""),
    };
    app.last_command = command.to_string();
    match name {
        "" => {}
        "jalankan" | "jalan" => {
            app.run_source();
            *mode = Mode::Normal;
        }
        "contoh" | "muat" => {
            let arg = rest.split_whitespace().next().unwrap_or("");
            if arg.is_empty() {
                app.help = false;
                app.notice = Some(
                    "contoh: 1 keluarga · 2 sosial · 3 siklus · 4 berkas. contoh N memuat ke SUMBER."
                        .to_string(),
                );
                app.status = "contoh tersedia · 1..4".to_string();
                app.status_kind = StatusKind::Info;
            } else {
                match arg.parse::<usize>() {
                    Ok(index) if index >= 1 && index <= EXAMPLES.len() => {
                        app.load_example(index - 1);
                    }
                    _ => {
                        app.notice = Some(format!(
                            "contoh '{}' tidak ada; pilih 1..{}.",
                            arg,
                            EXAMPLES.len()
                        ));
                        app.status = "contoh tidak dikenal".to_string();
                        app.status_kind = StatusKind::Error;
                    }
                }
            }
            *mode = Mode::Normal;
        }
        "bersihkan" | "hapus" => {
            app.clear_log();
            *mode = Mode::Normal;
        }
        "bantuan" | "?" => {
            app.show_help();
            *mode = Mode::Help;
        }
        "sunting" | "ubah" => {
            *edit = app.source.clone();
            app.help = false;
            *mode = Mode::Edit;
        }
        "tampilan" | "peta" => {
            app.toggle_view();
            *mode = Mode::Normal;
        }
        "keluar" | "keluar!" | "selesai" => *quit = true,
        other => {
            if let Ok(n) = other.parse::<usize>() {
                let index = n.saturating_sub(1);
                if index < EXAMPLES.len() {
                    app.load_example(index);
                } else {
                    app.unknown(other);
                }
            } else {
                app.unknown(other);
            }
            *mode = Mode::Normal;
        }
    }
}

// ---------------------------------------------------------------------------
// Melukis
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn paint(canvas: &mut Canvas, doc: &Document, app: &App, input: &str, mode: Mode, edit: &str) {
    let background = doc
        .root
        .latar
        .map(rgb_ui)
        .unwrap_or((0.014, 0.069, 0.105));
    canvas.fill(0.0, 0.0, canvas.w as f64, canvas.h as f64, background);

    let (bars, panels) = layout(doc, canvas.w as f64, canvas.h as f64);
    for placed in &bars {
        draw_bar(canvas, doc, placed, app, input, mode);
    }
    for placed in &panels {
        draw_ui_panel(canvas, doc, placed, app);
    }

    if mode == Mode::Edit {
        draw_editor(
            canvas,
            edit,
            pal(doc, "panel", (0.024, 0.106, 0.157)),
            pal(doc, "garis", (0.075, 0.208, 0.271)),
            pal(doc, "aksen", (0.949, 0.651, 0.353)),
            pal(doc, "tinta", (0.910, 0.969, 0.945)),
            pal(doc, "redup", (0.494, 0.620, 0.667)),
        );
    }
    if mode == Mode::Help {
        draw_help(
            canvas,
            doc,
            pal(doc, "panel", (0.024, 0.106, 0.157)),
            pal(doc, "garis", (0.075, 0.208, 0.271)),
            pal(doc, "aksen", (0.949, 0.651, 0.353)),
            pal(doc, "tinta", (0.910, 0.969, 0.945)),
            pal(doc, "redup", (0.494, 0.620, 0.667)),
            pal(doc, "mint", (0.498, 0.878, 0.765)),
        );
    }
}

// ---------------------------------------------------------------------------
// Tata letak dari dokumen fthui
// ---------------------------------------------------------------------------

struct Placed<'a> {
    node: &'a UiNode,
    rect: Rect,
}

fn resolve_tracks(tracks: &[Track], total: f64, gap: f64) -> Vec<f64> {
    let n = tracks.len();
    if n == 0 || total <= 0.0 {
        return vec![0.0; n];
    }
    let usable = (total - gap * (n as f64 - 1.0)).max(0.0);
    let mut fixed = 0.0f64;
    let mut weight = 0.0f64;
    for track in tracks {
        match *track {
            Track::Fixed(value) => fixed += value as f64,
            Track::Percent(percent) => fixed += usable * percent / 100.0,
            Track::Fill(value) => weight += value.max(0.0),
        }
    }
    let spare = (usable - fixed).max(0.0);
    let mut out = Vec::with_capacity(n);
    for track in tracks {
        let value = match *track {
            Track::Fixed(value) => value as f64,
            Track::Percent(percent) => usable * percent / 100.0,
            Track::Fill(value) => {
                if weight > 0.0 {
                    spare * value.max(0.0) / weight
                } else {
                    0.0
                }
            }
        };
        out.push(value.max(0.0));
    }
    out
}

fn layout<'a>(doc: &'a Document, width: f64, height: f64) -> (Vec<Placed<'a>>, Vec<Placed<'a>>) {
    let root = &doc.root;
    let margin = root.tepi.unwrap_or(0) as f64;
    let mut fixed = 0.0;
    for child in &root.children {
        if child.kind == NodeKind::Bilah {
            fixed += child.tinggi.unwrap_or(0) as f64;
        }
    }
    let fills = root
        .children
        .iter()
        .filter(|child| child.kind == NodeKind::Kisi)
        .count();
    let fill_height = if fills > 0 {
        (height - fixed).max(0.0) / fills as f64
    } else {
        0.0
    };

    let mut bars = Vec::new();
    let mut panels = Vec::new();
    let mut y = 0.0;
    for child in &root.children {
        let h = match child.kind {
            NodeKind::Bilah => child.tinggi.unwrap_or(0) as f64,
            NodeKind::Kisi => fill_height,
            _ => 0.0,
        };
        match child.kind {
            NodeKind::Bilah => bars.push(Placed {
                node: child,
                rect: Rect {
                    x: 0.0,
                    y,
                    w: width,
                    h,
                },
            }),
            NodeKind::Kisi => {
                let rect = Rect {
                    x: margin,
                    y,
                    w: (width - margin * 2.0).max(0.0),
                    h,
                };
                place_grid(child, rect, &mut panels);
            }
            _ => {}
        }
        y += h;
    }
    (bars, panels)
}

fn place_grid<'a>(grid: &'a UiNode, rect: Rect, out: &mut Vec<Placed<'a>>) {
    if grid.children.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let cols = if grid.kolom.is_empty() {
        vec![Track::Fill(1.0)]
    } else {
        grid.kolom.clone()
    };
    let rows = if grid.baris.is_empty() {
        vec![Track::Fill(1.0)]
    } else {
        grid.baris.clone()
    };
    let gap = grid.celah as f64;
    let col_w = resolve_tracks(&cols, rect.w, gap);
    let row_h = resolve_tracks(&rows, rect.h, gap);
    let ncols = cols.len();
    let nrows = rows.len();

    let mut xs = Vec::with_capacity(ncols);
    let mut x = rect.x;
    for value in &col_w {
        xs.push(x);
        x += value + gap;
    }
    let mut ys = Vec::with_capacity(nrows);
    let mut y = rect.y;
    for value in &row_h {
        ys.push(y);
        y += value + gap;
    }

    for (index, child) in grid.children.iter().enumerate() {
        let (kolom, baris) = child
            .pada
            .unwrap_or(((index % ncols) + 1, (index / ncols) + 1));
        let c0 = kolom.saturating_sub(1).min(ncols - 1);
        let r0 = baris.saturating_sub(1).min(nrows - 1);
        let cspan = child.rentangkolkolom.max(1).min(ncols - c0);
        let rspan = child.rentangbaris.max(1).min(nrows - r0);
        let mut w = 0.0;
        for k in 0..cspan {
            w += col_w[c0 + k];
        }
        if cspan > 1 {
            w += gap * (cspan - 1) as f64;
        }
        let mut h = 0.0;
        for k in 0..rspan {
            h += row_h[r0 + k];
        }
        if rspan > 1 {
            h += gap * (rspan - 1) as f64;
        }
        out.push(Placed {
            node: child,
            rect: Rect {
                x: xs[c0],
                y: ys[r0],
                w,
                h,
            },
        });
    }
}

// ---------------------------------------------------------------------------
// Bilah: judul, alat, masukan, status
// ---------------------------------------------------------------------------

fn draw_bar(
    canvas: &mut Canvas,
    doc: &Document,
    placed: &Placed,
    app: &App,
    input: &str,
    mode: Mode,
) {
    let node = placed.node;
    let rect = placed.rect;
    let background = node
        .latar
        .map(rgb_ui)
        .unwrap_or(pal(doc, "dasar", (0.014, 0.069, 0.105)));
    let ink = node
        .tinta
        .map(rgb_ui)
        .unwrap_or(pal(doc, "tinta", (0.910, 0.969, 0.945)));
    let accent = pal(doc, "aksen", (0.949, 0.651, 0.353));
    let muted = pal(doc, "redup", (0.494, 0.620, 0.667));

    if node.role != "judul" && node.role != "alat" && node.role != "masukan" && node.role != "status"
    {
        canvas.fill(rect.x, rect.y, rect.w, rect.h, background);
        return;
    }

    match node.role.as_str() {
        "judul" => {
            let badge_y = rect.y + 14.0;
            let deep = pal(doc, "dalam", (0.032, 0.149, 0.204));
            let cell = pal(doc, "sel", (0.031, 0.125, 0.169));
            let line = pal(doc, "garis", (0.075, 0.208, 0.271));
            let mint = pal(doc, "mint", (0.498, 0.878, 0.765));
            canvas.rounded(18.0, badge_y, 36.0, 36.0, 12.0, Some(deep), Some(accent));
            canvas.text_bold(28.0, badge_y + 7.0, 15.0, accent, node.glif.as_deref().unwrap_or("◈"));

            let address_w = (canvas.w as f64 * 0.34).clamp(200.0, 400.0);
            let ax = canvas.w as f64 - address_w - 18.0;
            let brand_room = (ax - 76.0).max(80.0);
            canvas.text_fit(
                64.0,
                badge_y + 3.0,
                17.0,
                ink,
                node.judul.as_deref().unwrap_or("FATHOM ATLAS"),
                brand_room,
            );
            if let Some(subtitle) = &node.subjudul {
                canvas.text_fit(64.0, badge_y + 24.0, 11.5, muted, subtitle, brand_room);
            }
            canvas.rounded(
                ax,
                badge_y + 4.0,
                address_w,
                28.0,
                14.0,
                Some(cell),
                Some(line),
            );
            canvas.fill(ax + 11.0, badge_y + 12.0, 3.0, 12.0, mint);
            let address = format!(
                "{}{}",
                node.alamat.as_deref().unwrap_or("fathom://atlas/"),
                app.file
            );
            canvas.text_fit(
                ax + 22.0,
                badge_y + 9.0,
                11.5,
                muted,
                &address,
                address_w - 34.0,
            );
        }
        "alat" => {
            let cell = pal(doc, "sel", (0.031, 0.125, 0.169));
            let line = pal(doc, "garis", (0.075, 0.208, 0.271));
            let deep = pal(doc, "dalam", (0.032, 0.149, 0.204));
            let mut bx = 18.0;
            let by = rect.y + 4.0;
            let buttons: Vec<&str> = if node.tombol.is_empty() {
                vec!["jalankan"]
            } else {
                node.tombol.iter().map(String::as_str).collect()
            };
            for (index, label) in buttons.iter().enumerate() {
                let w = (canvas.text_width(12.0, label) + 34.0).max(74.0).min(140.0);
                if bx + w > canvas.w as f64 - 18.0 {
                    break;
                }
                let hot = index == 0;
                let (fill, border, fg) = if hot {
                    (Some(deep), Some(accent), accent)
                } else {
                    (Some(cell), Some(line), muted)
                };
                canvas.rounded(bx, by, w, 30.0, 8.0, fill, border);
                canvas.text(bx + 12.0, by + 7.0, 12.0, fg, label);
                bx += w + 7.0;
            }
        }
        "masukan" => {
            let cell = pal(doc, "sel", (0.031, 0.125, 0.169));
            let line = pal(doc, "garis", (0.075, 0.208, 0.271));
            let y = rect.y + 1.0;
            canvas.rounded(
                18.0,
                y,
                canvas.w as f64 - 36.0,
                30.0,
                9.0,
                Some(cell),
                Some(line),
            );
            canvas.text(28.0, y + 7.0, 12.0, accent, "fathom>");
            let text_x = 28.0 + canvas.text_width(12.0, "fathom>") + 10.0;
            canvas.text_fit(
                text_x,
                y + 7.0,
                12.5,
                ink,
                input,
                canvas.w as f64 - text_x - 30.0,
            );
            if mode == Mode::Normal {
                let caret_x = text_x + canvas.text_width(12.5, input);
                canvas.fill(caret_x + 1.0, y + 7.0, 1.5, 15.0, accent);
            }
        }
        "status" => {
            let deep = pal(doc, "dalam", (0.032, 0.149, 0.204));
            let mint = pal(doc, "mint", (0.498, 0.878, 0.765));
            let warn = pal(doc, "peringatan", (1.0, 0.494, 0.455));
            canvas.fill(rect.x, rect.y, rect.w, rect.h, deep);
            let (dot, dot_colour) = match app.status_kind {
                StatusKind::Idle => ("●", muted),
                StatusKind::Ok => ("✓", mint),
                StatusKind::Error => ("✗", warn),
                StatusKind::Info => ("▸", accent),
            };
            canvas.text(16.0, rect.y + 7.0, 11.0, dot_colour, dot);
            let status_x = 16.0 + canvas.text_width(11.5, dot) + 8.0;
            let status_w = canvas.text_width(11.0, &app.status).min(canvas.w as f64 * 0.32);
            canvas.text_fit(status_x, rect.y + 7.0, 11.0, ink, &app.status, status_w);
            let right = if app.last_command.is_empty() {
                node.aksi
                    .as_deref()
                    .unwrap_or("jalankan · bantuan · sunting")
                    .to_string()
            } else {
                format!("terakhir: {}", app.last_command)
            };
            let right_w = (canvas.text_width(10.5, &right) + 2.0).min(canvas.w as f64 * 0.30);
            let right_x = canvas.w as f64 - right_w - 16.0;
            let center = format!(
                "{} · {} baris · {}",
                app.file,
                app.source.lines().count(),
                if app.view == 0 { "peta" } else { "data" }
            );
            let center_x = status_x + status_w + 18.0;
            let center_room = right_x - center_x - 18.0;
            if center_room > 60.0 {
                canvas.text_fit(center_x, rect.y + 7.0, 10.5, muted, &center, center_room);
            }
            canvas.text_fit(right_x, rect.y + 7.0, 10.5, muted, &right, right_w);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Panel: katalog, sumber, keluaran, peta, sintaks
// ---------------------------------------------------------------------------

fn draw_ui_panel(canvas: &mut Canvas, doc: &Document, placed: &Placed, app: &App) {
    let node = placed.node;
    let rect = placed.rect;
    let background = node
        .latar
        .map(rgb_ui)
        .unwrap_or(pal(doc, "panel", (0.024, 0.106, 0.157)));
    let border = pal(doc, "garis", (0.075, 0.208, 0.271));
    let accent = pal(doc, "aksen", (0.949, 0.651, 0.353));
    let ink = node
        .tinta
        .map(rgb_ui)
        .unwrap_or(pal(doc, "tinta", (0.910, 0.969, 0.945)));
    let muted = pal(doc, "redup", (0.494, 0.620, 0.667));

    let mut title = match (node.glif.as_deref(), node.judul.as_deref()) {
        (Some(glyph), Some(text)) if !glyph.is_empty() => format!("{} {}", glyph, text),
        (_, Some(text)) => text.to_string(),
        (Some(glyph), None) => glyph.to_string(),
        (None, None) => node.role.to_uppercase(),
    };
    if node.role == "sumber" {
        title = format!("{} · {} · {} baris", title, app.file, app.source.lines().count());
    }
    if node.role == "catatan" && app.output_error {
        title = format!("{} · galat", title);
    }
    draw_panel(
        canvas,
        rect,
        &title,
        node.aksi.as_deref().unwrap_or(""),
        background,
        border,
        accent,
        muted,
    );

    let body = Rect {
        x: rect.x + 14.0,
        y: rect.y + 42.0,
        w: (rect.w - 28.0).max(0.0),
        h: (rect.h - 52.0).max(0.0),
    };
    canvas.push_clip(body.x - 4.0, body.y - 4.0, body.w + 8.0, body.h + 8.0);
    match node.role.as_str() {
        "katalog" => draw_katalog(canvas, doc, body, app, ink, accent, muted),
        "sumber" => draw_source(canvas, body, app, ink, muted),
        "catatan" => draw_output(canvas, body, app, ink, muted),
        "peta" => draw_peta(canvas, body, app, ink, accent, muted),
        "sintaks" => draw_sintaks(canvas, doc, body, node, ink, accent, muted),
        _ => {}
    }
    canvas.pop_clip();
}

fn draw_panel(
    canvas: &mut Canvas,
    rect: Rect,
    title: &str,
    action: &str,
    panel: (f64, f64, f64),
    line: (f64, f64, f64),
    accent: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    canvas.rounded(rect.x, rect.y, rect.w, rect.h, 10.0, Some(panel), Some(line));
    let action_label = if action.is_empty() {
        String::new()
    } else {
        format!("[{}]", action)
    };
    let action_w = if action_label.is_empty() {
        0.0
    } else {
        canvas.text_width(9.5, &action_label) + 10.0
    };
    canvas.text_fit(
        rect.x + 14.0,
        rect.y + 13.0,
        11.5,
        accent,
        title,
        (rect.w - 28.0 - action_w).max(10.0),
    );
    if !action_label.is_empty() {
        let width = canvas.text_width(9.5, &action_label);
        canvas.text_fit(
            rect.x + rect.w - 14.0 - width,
            rect.y + 14.0,
            9.5,
            muted,
            &action_label,
            width + 2.0,
        );
    }
    canvas.line(
        rect.x + 12.0,
        rect.y + 32.0,
        rect.x + rect.w - 12.0,
        rect.y + 32.0,
        line,
    );
}

fn draw_katalog(
    canvas: &mut Canvas,
    doc: &Document,
    body: Rect,
    app: &App,
    ink: (f64, f64, f64),
    accent: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let cell = pal(doc, "sel", (0.031, 0.125, 0.169));
    let mut y = body.y;
    canvas.text(body.x, y, 10.5, accent, "CONTOH");
    y += 20.0;
    for (index, (name, file, _)) in EXAMPLES.iter().enumerate() {
        if y + 26.0 > body.y + body.h - 24.0 {
            break;
        }
        let active = index == app.example;
        if active {
            canvas.rounded(body.x - 6.0, y - 5.0, body.w + 12.0, 27.0, 7.0, Some(cell), None);
            canvas.fill(body.x - 6.0, y - 5.0, 3.0, 27.0, accent);
        }
        canvas.text(
            body.x,
            y,
            11.5,
            if active { accent } else { ink },
            &format!("{}", index + 1),
        );
        canvas.text_fit(
            body.x + 20.0,
            y,
            11.5,
            if active { accent } else { ink },
            name,
            body.w - 24.0,
        );
        canvas.text_fit(body.x + 20.0, y + 13.0, 9.5, muted, file, body.w - 24.0);
        y += 34.0;
    }
    y += 6.0;
    canvas.text(body.x, y, 10.5, accent, "GRAF DI SUMBER");
    y += 19.0;
    if let Some(error) = &app.graph_error {
        canvas.text_fit(body.x, y, 10.5, muted, "sumber belum bisa diurai", body.w);
        y += 17.0;
        canvas.text_fit(body.x, y, 9.5, muted, error, body.w);
        y += 18.0;
    } else if app.graphs.is_empty() {
        canvas.text_fit(body.x, y, 10.5, muted, "(belum ada graf)", body.w);
        y += 18.0;
    } else {
        for graph in app.graphs.iter().take(4) {
            if y > body.y + body.h - 24.0 {
                break;
            }
            canvas.text_fit(
                body.x,
                y,
                11.0,
                pal(doc, "mint", (0.498, 0.878, 0.765)),
                &format!("◇ {}", graph.name),
                body.w,
            );
            y += 16.0;
            canvas.text_fit(
                body.x + 12.0,
                y,
                9.5,
                muted,
                &format!("{} simpul · {} sisi", graph.nodes.len(), graph.edges.len()),
                body.w - 12.0,
            );
            y += 20.0;
        }
    }
    if y + 40.0 < body.y + body.h {
        let line = pal(doc, "garis", (0.075, 0.208, 0.271));
        canvas.line(body.x, body.y + body.h - 36.0, body.x + body.w, body.y + body.h - 36.0, line);
        canvas.text(body.x, body.y + body.h - 26.0, 9.5, muted, "◇ simpul · → sisi");
        canvas.text(body.x, body.y + body.h - 12.0, 9.5, muted, "▸ contoh aktif");
    }
}

fn draw_source(
    canvas: &mut Canvas,
    body: Rect,
    app: &App,
    ink: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let lines: Vec<&str> = app.source.lines().collect();
    let code_x = body.x + 38.0;
    let mut row_y = body.y;
    let room = ((body.h / 17.5).max(1.0)) as usize;
    let max_rows = if lines.len() > room {
        room.saturating_sub(1).max(1)
    } else {
        room
    };
    let first = if let Some(error) = app.error_line {
        if error > max_rows {
            error.saturating_sub(max_rows / 2).min(lines.len())
        } else {
            0
        }
    } else {
        0
    };
    for (offset, code) in lines.iter().skip(first).take(max_rows).enumerate() {
        let number = first + offset + 1;
        let is_error = app.error_line == Some(number);
        canvas.text(body.x + 2.0, row_y, 10.5, muted, &format!("{:>3}", number));
        let trimmed = code.trim_start();
        let colour = if is_error {
            pal_of_warn()
        } else if trimmed.starts_with('#') || trimmed.starts_with("//") {
            (0.44, 0.56, 0.42)
        } else {
            ink
        };
        canvas.text_fit(
            code_x,
            row_y,
            12.0,
            colour,
            code,
            (body.x + body.w - code_x).max(0.0),
        );
        row_y += 17.5;
    }
    if lines.is_empty() {
        canvas.text(code_x, row_y, 11.5, muted, "(kosong — ketik sunting)");
    }
    if lines.len() > first + max_rows {
        canvas.text_fit(
            code_x,
            body.y + body.h - 12.0,
            9.5,
            muted,
            &format!("… {} baris lagi", lines.len() - first - max_rows),
            body.w - 40.0,
        );
    }
}

fn pal_of_warn() -> (f64, f64, f64) {
    (1.0, 0.494, 0.455)
}

fn draw_output(
    canvas: &mut Canvas,
    body: Rect,
    app: &App,
    ink: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let mut out_lines: Vec<String> = Vec::new();
    if app.output.is_empty() {
        if let Some(notice) = &app.notice {
            out_lines.extend(wrap(canvas, notice, 11.5, body.w));
        } else {
            out_lines.push("jalankan untuk mengeksekusi SUMBER.".to_string());
            out_lines.push("contoh 2 memuat jaringan sosial.".to_string());
        }
    } else {
        for raw in app.output.lines() {
            if raw.is_empty() {
                out_lines.push(String::new());
            } else {
                out_lines.extend(wrap(canvas, raw, 11.5, body.w));
            }
        }
    }
    let colour = if app.output_error {
        pal_of_warn()
    } else {
        ink
    };
    let mut oy = body.y;
    let rows = ((body.h / 16.0).max(1.0)) as usize;
    for text in out_lines.iter().take(rows) {
        canvas.text_fit(body.x, oy, 11.5, colour, text, body.w);
        oy += 16.0;
    }
    if out_lines.len() > rows && oy < body.y + body.h - 12.0 {
        canvas.text_fit(
            body.x,
            oy,
            9.5,
            muted,
            &format!("… {} baris lagi", out_lines.len() - rows),
            body.w,
        );
    }
}

fn draw_peta(
    canvas: &mut Canvas,
    body: Rect,
    app: &App,
    ink: (f64, f64, f64),
    _accent: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let mint = (0.498, 0.878, 0.765);
    let mut py = body.y;
    if app.graphs.is_empty() {
        canvas.text_fit(body.x, py, 10.5, muted, "(peta kosong)", body.w);
        return;
    }
    for graph in app.graphs.iter().take(3) {
        if py > body.y + body.h - 24.0 {
            break;
        }
        canvas.text_fit(
            body.x,
            py,
            11.0,
            mint,
            &format!("◇ {}", graph.name),
            body.w,
        );
        py += 17.0;
        if app.view == 0 {
            for (from, to) in graph.edges.iter().take(5) {
                if py > body.y + body.h - 18.0 {
                    break;
                }
                canvas.text_fit(
                    body.x + 12.0,
                    py,
                    10.5,
                    ink,
                    &format!("{} → {}", from, to),
                    body.w - 12.0,
                );
                py += 15.5;
            }
        } else {
            canvas.text_fit(
                body.x + 12.0,
                py,
                10.0,
                muted,
                &format!("{} simpul · {} sisi", graph.nodes.len(), graph.edges.len()),
                body.w - 12.0,
            );
            py += 15.5;
            canvas.text_fit(
                body.x + 12.0,
                py,
                10.0,
                ink,
                &graph.nodes.join(", "),
                body.w - 12.0,
            );
            py += 18.0;
        }
        py += 4.0;
    }
}

fn draw_sintaks(
    canvas: &mut Canvas,
    doc: &Document,
    body: Rect,
    node: &UiNode,
    ink: (f64, f64, f64),
    accent: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let chips: Vec<&str> = node.keping.iter().map(String::as_str).collect();
    let hints: Vec<&str> = node.petunjuk.iter().map(String::as_str).collect();
    let cell = pal(doc, "sel", (0.031, 0.125, 0.169));
    let line = pal(doc, "garis", (0.075, 0.208, 0.271));
    let mint = pal(doc, "mint", (0.498, 0.878, 0.765));
    let mut cx = body.x;
    let mut cy = body.y;
    for chip in chips.iter() {
        let chip_w = canvas.text_width(10.0, chip) + 18.0;
        if cx + chip_w > body.x + body.w {
            cx = body.x;
            cy += 23.0;
        }
        if cy > body.y + body.h - 64.0 {
            break;
        }
        canvas.rounded(cx, cy - 3.0, chip_w, 19.0, 6.0, Some(cell), Some(line));
        canvas.text(cx + 9.0, cy + 1.0, 10.0, mint, chip);
        cx += chip_w + 6.0;
    }
    let mut hy = (cy + 30.0).max(body.y);
    if hy < body.y + body.h - 40.0 {
        canvas.text_fit(body.x, hy, 9.5, accent, "CEPAT", body.w);
        hy += 16.0;
        for hint in hints.iter() {
            if hy > body.y + body.h - 14.0 {
                break;
            }
            canvas.text_fit(body.x, hy, 9.5, muted, hint, body.w);
            hy += 14.0;
        }
    }
    let _ = ink;
}

fn draw_editor(
    canvas: &mut Canvas,
    edit: &str,
    panel: (f64, f64, f64),
    line: (f64, f64, f64),
    accent: (f64, f64, f64),
    ink: (f64, f64, f64),
    muted: (f64, f64, f64),
) {
    let r = Rect {
        x: 70.0,
        y: 84.0,
        w: canvas.w as f64 - 140.0,
        h: canvas.h as f64 - 160.0,
    };
    canvas.fill(0.0, 0.0, canvas.w as f64, canvas.h as f64, (0.010, 0.043, 0.067));
    canvas.rounded(r.x, r.y, r.w, r.h, 12.0, Some(panel), Some(line));
    canvas.text_bold(r.x + 20.0, r.y + 15.0, 13.5, accent, "SUNTING SUMBER · Esc menyimpan");
    canvas.line(r.x + 16.0, r.y + 42.0, r.x + r.w - 16.0, r.y + 42.0, line);
    let mut y = r.y + 56.0;
    for (index, code) in edit.lines().enumerate() {
        if y > r.y + r.h - 34.0 {
            break;
        }
        canvas.text(r.x + 20.0, y, 10.5, muted, &format!("{:>3}", index + 1));
        canvas.text_fit(r.x + 54.0, y, 12.0, ink, code, r.w - 78.0);
        y += 17.5;
    }
    canvas.text_fit(
        r.x + 20.0,
        r.y + r.h - 26.0,
        10.0,
        muted,
        "Enter = baris baru · Backspace = hapus · Esc = simpan ke suntingan.fth",
        r.w - 40.0,
    );
}

fn draw_help(
    canvas: &mut Canvas,
    doc: &Document,
    panel: (f64, f64, f64),
    line: (f64, f64, f64),
    accent: (f64, f64, f64),
    ink: (f64, f64, f64),
    muted: (f64, f64, f64),
    mint: (f64, f64, f64),
) {
    let r = Rect {
        x: 190.0,
        y: 90.0,
        w: canvas.w as f64 - 380.0,
        h: canvas.h as f64 - 190.0,
    };
    canvas.fill(0.0, 0.0, canvas.w as f64, canvas.h as f64, (0.010, 0.043, 0.067));
    canvas.rounded(r.x, r.y, r.w, r.h, 14.0, Some(panel), Some(line));
    let lines = &doc.root.bantuan;
    let title = lines
        .first()
        .map(String::as_str)
        .unwrap_or("BANTUAN · FATHOM ATLAS");
    canvas.text_bold(r.x + 24.0, r.y + 17.0, 14.0, accent, title);
    canvas.line(r.x + 20.0, r.y + 46.0, r.x + r.w - 20.0, r.y + 46.0, line);
    let mut y = r.y + 60.0;
    for line_text in lines.iter().skip(1) {
        if y > r.y + r.h - 28.0 {
            break;
        }
        if line_text.is_empty() {
            y += 8.0;
            continue;
        }
        let colour = if line_text.starts_with("Tanpa") || line_text.starts_with("Esc") {
            mint
        } else {
            ink
        };
        canvas.text_fit(r.x + 24.0, y, 11.0, colour, line_text, r.w - 48.0);
        y += 18.0;
    }
    canvas.text_fit(
        r.x + 24.0,
        r.y + r.h - 24.0,
        10.0,
        muted,
        "Esc / Enter = tutup · ketik perintah di baris fathom>",
        r.w - 48.0,
    );
}

fn pal(doc: &Document, name: &str, fallback: (f64, f64, f64)) -> (f64, f64, f64) {
    doc.color(name).map(rgb_ui).unwrap_or(fallback)
}

fn rgb_ui(colour: crate::ui_lang::Rgb) -> (f64, f64, f64) {
    (
        colour.0 as f64 / 255.0,
        colour.1 as f64 / 255.0,
        colour.2 as f64 / 255.0,
    )
}

fn wrap(canvas: &Canvas, text: &str, size: f64, width: f64) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split(' ') {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if canvas.text_width(size, &candidate) <= width {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if canvas.text_width(size, word) <= width {
            current = word.to_string();
            continue;
        }
        for ch in word.chars() {
            let grown = format!("{current}{ch}");
            if canvas.text_width(size, &grown) > width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current.push(ch);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}
