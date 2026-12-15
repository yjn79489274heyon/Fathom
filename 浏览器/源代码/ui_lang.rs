//! Fathom UI language (`fthui`) — an interface description language that is
//! deliberately separate from the Fathom programming language (`.fth`).
//!
//! A document declares a palette, one `layar` root, bars (`bilah`), a grid
//! (`kisi`) and panels (`panel`).  The terminal browser and the self-drawn
//! graphical browser both consume the same parsed model; neither hard-codes
//! the layout any more.
//!
//! The grammar is line-oriented but not indentation-sensitive:
//!
//! ```text
//! palet {
//!   dasar rgb(4, 18, 28)
//!   panel rgb(7, 30, 44)
//! }
//!
//! layar layar judul "Fathom Atlas" lebar 100 tinggi 32 latar dasar {
//!   bilah kepala peran judul judul "FATHOM ATLAS" tinggi 1
//!   kisi papan kolom [persen(31), isi(1), persen(31)] celah 1 {
//!     panel katalog peran katalog judul "KATALOG GRAF" pada (1, 1)
//!   }
//!   bilah status peran status judul "fthui" tinggi 1
//! }
//! ```
//!
//! Errors carry a line number and use the `Fathom ui error [line N]: ...`
//! format, matching the rest of the runtime.

#![allow(dead_code)] // a document field may be read by only one of the two renderers

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;

// ---------------------------------------------------------------------------
// Public model
// ---------------------------------------------------------------------------

/// RGBA-free colour, shared by both renderers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// One grid track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    /// Fixed size: terminal cells or pixels depending on the renderer.
    Fixed(usize),
    /// Percentage of the available space.
    Percent(f64),
    /// Fraction of the remaining space.
    Fill(f64),
}

/// Structural node kinds.  What a node *means* (a source panel, a status bar)
/// is its `peran` (role), not its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Layar,
    Bilah,
    Kisi,
    Panel,
}

impl NodeKind {
    pub fn name(self) -> &'static str {
        match self {
            NodeKind::Layar => "layar",
            NodeKind::Bilah => "bilah",
            NodeKind::Kisi => "kisi",
            NodeKind::Panel => "panel",
        }
    }

    fn from_name(name: &str) -> Option<NodeKind> {
        match name {
            "layar" => Some(NodeKind::Layar),
            "bilah" => Some(NodeKind::Bilah),
            "kisi" => Some(NodeKind::Kisi),
            "panel" => Some(NodeKind::Panel),
            _ => None,
        }
    }
}

/// One declared interface node.
#[derive(Clone, Debug)]
pub struct UiNode {
    pub id: String,
    pub kind: NodeKind,
    pub role: String,
    pub judul: Option<String>,
    pub glif: Option<String>,
    pub aksi: Option<String>,
    pub subjudul: Option<String>,
    pub alamat: Option<String>,
    pub tombol: Vec<String>,
    pub keping: Vec<String>,
    pub petunjuk: Vec<String>,
    pub bantuan: Vec<String>,
    pub latar: Option<Rgb>,
    pub tinta: Option<Rgb>,
    pub lebar: Option<usize>,
    pub tinggi: Option<usize>,
    pub tepi: Option<usize>,
    pub kolom: Vec<Track>,
    pub baris: Vec<Track>,
    pub celah: usize,
    pub pada: Option<(usize, usize)>,
    pub rentangbaris: usize,
    pub rentangkolkolom: usize,
    pub children: Vec<UiNode>,
    pub line: usize,
}

impl UiNode {
    fn new(id: String, kind: NodeKind, line: usize) -> UiNode {
        UiNode {
            id,
            kind,
            role: String::new(),
            judul: None,
            glif: None,
            aksi: None,
            subjudul: None,
            alamat: None,
            tombol: Vec::new(),
            keping: Vec::new(),
            petunjuk: Vec::new(),
            bantuan: Vec::new(),
            latar: None,
            tinta: None,
            lebar: None,
            tinggi: None,
            tepi: None,
            kolom: Vec::new(),
            baris: Vec::new(),
            celah: 1,
            pada: None,
            rentangbaris: 1,
            rentangkolkolom: 1,
            children: Vec::new(),
            line,
        }
    }
}

/// A parsed interface document.
#[derive(Clone, Debug)]
pub struct Document {
    pub name: String,
    pub palette: Vec<(String, Rgb)>,
    pub root: UiNode,
}

impl Document {
    /// Look up a palette colour by name.
    pub fn color(&self, name: &str) -> Option<Rgb> {
        self.palette
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| *value)
    }

    /// Find the first node with the given semantic role.
    pub fn role(&self, role: &str) -> Option<&UiNode> {
        fn find<'a>(node: &'a UiNode, role: &str) -> Option<&'a UiNode> {
            if node.role == role {
                return Some(node);
            }
            node.children.iter().find_map(|child| find(child, role))
        }
        if role.is_empty() {
            None
        } else {
            find(&self.root, role)
        }
    }

    /// Number of declared nodes, including the root.
    pub fn node_count(&self) -> usize {
        fn count(node: &UiNode) -> usize {
            1 + node.children.iter().map(count).sum::<usize>()
        }
        count(&self.root)
    }

    /// Semantic roles in declaration order, without duplicates.
    pub fn roles(&self) -> Vec<String> {
        let mut roles = Vec::new();
        collect_roles(&self.root, &mut roles);
        roles
    }

    /// Plain-text summary used by `GET /api/ui` and `fathom ui --summary`.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        out.push_str("Fathom UI — ringkasan antarmuka\n");
        out.push_str(&format!("sumber: {}\n", self.name));
        out.push_str("bahasa: fthui · dokumen antarmuka terpisah dari bahasa .fth\n");
        if !self.palette.is_empty() {
            let entries: Vec<String> = self
                .palette
                .iter()
                .map(|(name, colour)| format!("{} {}", name, color_label(*colour)))
                .collect();
            out.push_str(&format!("palet: {}\n", entries.join(" · ")));
        }
        out.push_str(&format!(
            "akar: {} {}x{} · latar {} · tinta {}\n",
            self.root.id,
            self.root.lebar.unwrap_or(0),
            self.root.tinggi.unwrap_or(0),
            optional_color(self.root.latar),
            optional_color(self.root.tinta),
        ));
        for child in &self.root.children {
            describe_node(child, 1, &mut out);
        }
        out.push_str(&format!("peran: {}\n", self.roles().join(" · ")));
        out
    }
}

fn describe_node(node: &UiNode, depth: usize, out: &mut String) {
    let mut head = format!("{}: {}", node.id, node.kind.name());
    if !node.role.is_empty() {
        head.push_str(&format!(" ({})", node.role));
    }
    let mut parts = vec![head];
    if let Some(lebar) = node.lebar {
        parts.push(format!("lebar {}", lebar));
    }
    if let Some(tinggi) = node.tinggi {
        parts.push(format!("tinggi {}", tinggi));
    }
    if !node.kolom.is_empty() {
        parts.push(format!(
            "kolom {}",
            node.kolom
                .iter()
                .map(track_label)
                .collect::<Vec<String>>()
                .join(" ")
        ));
    }
    if !node.baris.is_empty() {
        parts.push(format!(
            "baris {}",
            node.baris
                .iter()
                .map(track_label)
                .collect::<Vec<String>>()
                .join(" ")
        ));
    }
    if !node.kolom.is_empty() || !node.baris.is_empty() {
        parts.push(format!("celah {}", node.celah));
    }
    if let Some(latar) = node.latar {
        parts.push(format!("latar {}", color_label(latar)));
    }
    if let Some(tinta) = node.tinta {
        parts.push(format!("tinta {}", color_label(tinta)));
    }
    if let Some(judul) = &node.judul {
        parts.push(format!("judul \"{}\"", judul));
    }
    if let Some(glif) = &node.glif {
        parts.push(format!("glif {}", glif));
    }
    if let Some(aksi) = &node.aksi {
        parts.push(format!("aksi \"{}\"", aksi));
    }
    if let Some((kolom, baris)) = node.pada {
        parts.push(format!("pada {},{}", kolom, baris));
    }
    if node.rentangbaris != 1 {
        parts.push(format!("rentangbaris {}", node.rentangbaris));
    }
    if node.rentangkolkolom != 1 {
        parts.push(format!("rentangkolkolom {}", node.rentangkolkolom));
    }
    out.push_str(&"  ".repeat(depth));
    out.push_str(&parts.join(" · "));
    out.push('\n');
    for child in &node.children {
        describe_node(child, depth + 1, out);
    }
}

fn collect_roles(node: &UiNode, out: &mut Vec<String>) {
    if !node.role.is_empty() && !out.iter().any(|role| role == &node.role) {
        out.push(node.role.clone());
    }
    for child in &node.children {
        collect_roles(child, out);
    }
}

fn track_label(track: &Track) -> String {
    match *track {
        Track::Fixed(value) => format!("{}", value),
        Track::Percent(percent) => format!("{}%", percent),
        Track::Fill(weight) => format!("{}fr", weight),
    }
}

fn color_label(colour: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", colour.0, colour.1, colour.2)
}

fn optional_color(colour: Option<Rgb>) -> String {
    match colour {
        Some(value) => color_label(value),
        None => "bawaan".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct UiError {
    pub line: usize,
    pub message: String,
}

impl UiError {
    pub fn new(line: usize, message: impl Into<String>) -> UiError {
        UiError {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "Fathom ui error: {}", self.message)
        } else {
            write!(f, "Fathom ui error [line {}]: {}", self.line, self.message)
        }
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Num(usize),
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Comma,
    Eof,
}

fn token_label(token: &Token) -> String {
    match token {
        Token::Ident(name) => format!("'{}'", name),
        Token::Str(_) => "string".to_string(),
        Token::Num(value) => format!("angka {}", value),
        Token::LBrace => "'{'".to_string(),
        Token::RBrace => "'}'".to_string(),
        Token::LBracket => "'['".to_string(),
        Token::RBracket => "']'".to_string(),
        Token::LParen => "'('".to_string(),
        Token::RParen => "')'".to_string(),
        Token::Comma => "','".to_string(),
        Token::Eof => "akhir berkas".to_string(),
    }
}

fn lex(source: &str) -> Result<Vec<(Token, usize)>, UiError> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let mut line = 1usize;
    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '\n' => {
                line += 1;
                index += 1;
            }
            c if c.is_whitespace() => index += 1,
            '#' => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
            }
            '{' => {
                tokens.push((Token::LBrace, line));
                index += 1;
            }
            '}' => {
                tokens.push((Token::RBrace, line));
                index += 1;
            }
            '[' => {
                tokens.push((Token::LBracket, line));
                index += 1;
            }
            ']' => {
                tokens.push((Token::RBracket, line));
                index += 1;
            }
            '(' => {
                tokens.push((Token::LParen, line));
                index += 1;
            }
            ')' => {
                tokens.push((Token::RParen, line));
                index += 1;
            }
            ',' => {
                tokens.push((Token::Comma, line));
                index += 1;
            }
            '"' => {
                let start = line;
                index += 1;
                let mut value = String::new();
                let mut closed = false;
                while index < chars.len() {
                    match chars[index] {
                        '"' => {
                            closed = true;
                            index += 1;
                            break;
                        }
                        '\\' => {
                            index += 1;
                            match chars.get(index) {
                                Some('n') => value.push('\n'),
                                Some('t') => value.push('\t'),
                                Some('r') => value.push('\r'),
                                Some('"') => value.push('"'),
                                Some('\\') => value.push('\\'),
                                Some(other) => value.push(*other),
                                None => {}
                            }
                            index += 1;
                        }
                        '\n' => {
                            line += 1;
                            value.push('\n');
                            index += 1;
                        }
                        other => {
                            value.push(other);
                            index += 1;
                        }
                    }
                }
                if !closed {
                    return Err(UiError::new(start, "string tidak ditutup"));
                }
                tokens.push((Token::Str(value), start));
            }
            digit if digit.is_ascii_digit() => {
                let start = index;
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
                let raw: String = chars[start..index].iter().collect();
                let value = raw
                    .parse::<usize>()
                    .map_err(|_| UiError::new(line, format!("angka '{}' terlalu besar", raw)))?;
                tokens.push((Token::Num(value), line));
            }
            letter if letter.is_ascii_alphabetic() || letter == '_' => {
                let start = index;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric() || chars[index] == '_')
                {
                    index += 1;
                }
                let name: String = chars[start..index].iter().collect();
                tokens.push((Token::Ident(name), line));
            }
            other => {
                return Err(UiError::new(
                    line,
                    format!("karakter tak terduga '{}'", other),
                ))
            }
        }
    }
    tokens.push((Token::Eof, line));
    Ok(tokens)
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<(Token, usize)>,
    pos: usize,
    palette: Vec<(String, Rgb)>,
    ids: HashSet<String>,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].0
    }

    fn peek_line(&self) -> usize {
        self.tokens[self.pos.min(self.tokens.len() - 1)].1
    }

    fn bump(&mut self) -> (Token, usize) {
        let (token, line) = self.tokens[self.pos.min(self.tokens.len() - 1)].clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        (token, line)
    }

    fn eat_comma(&mut self) -> bool {
        if matches!(self.peek(), Token::Comma) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, wanted: Token, what: &str) -> Result<usize, UiError> {
        let (token, line) = self.bump();
        if token == wanted {
            Ok(line)
        } else {
            Err(UiError::new(
                line,
                format!("diharapkan {}, menemukan {}", what, token_label(&token)),
            ))
        }
    }

    fn expect_ident(&mut self) -> Result<(String, usize), UiError> {
        let (token, line) = self.bump();
        match token {
            Token::Ident(name) => Ok((name, line)),
            other => Err(UiError::new(
                line,
                format!("diharapkan pengenal, menemukan {}", token_label(&other)),
            )),
        }
    }

    fn expect_str(&mut self) -> Result<String, UiError> {
        let (token, line) = self.bump();
        match token {
            Token::Str(value) => Ok(value),
            other => Err(UiError::new(
                line,
                format!("diharapkan string, menemukan {}", token_label(&other)),
            )),
        }
    }

    fn expect_num(&mut self) -> Result<usize, UiError> {
        let (token, line) = self.bump();
        match token {
            Token::Num(value) => Ok(value),
            other => Err(UiError::new(
                line,
                format!("diharapkan angka, menemukan {}", token_label(&other)),
            )),
        }
    }

    fn parse_palette(&mut self) -> Result<(), UiError> {
        self.bump(); // palet
        self.expect(Token::LBrace, "'{' setelah palet")?;
        while !matches!(self.peek(), Token::RBrace | Token::Eof) {
            let (name, line) = self.expect_ident()?;
            if self.palette.iter().any(|(key, _)| key == &name) {
                return Err(UiError::new(
                    line,
                    format!("warna '{}' sudah ada di palet", name),
                ));
            }
            let colour = self.parse_rgb_literal()?;
            self.palette.push((name, colour));
        }
        self.expect(Token::RBrace, "'}' setelah palet")?;
        Ok(())
    }

    fn parse_rgb_literal(&mut self) -> Result<Rgb, UiError> {
        let (name, line) = self.expect_ident()?;
        if name != "rgb" {
            return Err(UiError::new(
                line,
                format!(
                    "palet hanya menerima rgb(r, g, b), menemukan '{}'",
                    name
                ),
            ));
        }
        self.expect(Token::LParen, "'(' setelah rgb")?;
        let red = self.expect_num()?;
        self.expect(Token::Comma, "',' di rgb")?;
        let green = self.expect_num()?;
        self.expect(Token::Comma, "',' di rgb")?;
        let blue = self.expect_num()?;
        self.expect(Token::RParen, "')' setelah rgb")?;
        if red > 255 || green > 255 || blue > 255 {
            return Err(UiError::new(
                line,
                "komponen rgb harus 0..255".to_string(),
            ));
        }
        Ok(Rgb(red as u8, green as u8, blue as u8))
    }

    fn parse_color(&mut self) -> Result<Rgb, UiError> {
        let (token, line) = self.bump();
        match token {
            Token::Ident(name) if name == "rgb" => {
                self.expect(Token::LParen, "'(' setelah rgb")?;
                let red = self.expect_num()?;
                self.expect(Token::Comma, "',' di rgb")?;
                let green = self.expect_num()?;
                self.expect(Token::Comma, "',' di rgb")?;
                let blue = self.expect_num()?;
                self.expect(Token::RParen, "')' setelah rgb")?;
                if red > 255 || green > 255 || blue > 255 {
                    return Err(UiError::new(
                        line,
                        "komponen rgb harus 0..255".to_string(),
                    ));
                }
                Ok(Rgb(red as u8, green as u8, blue as u8))
            }
            Token::Ident(name) => self
                .palette
                .iter()
                .find(|(key, _)| key == &name)
                .map(|(_, colour)| *colour)
                .ok_or_else(|| {
                    UiError::new(line, format!("warna '{}' tidak ada di palet", name))
                }),
            other => Err(UiError::new(
                line,
                format!(
                    "diharapkan warna (rgb(...) atau nama palet), menemukan {}",
                    token_label(&other)
                ),
            )),
        }
    }

    fn parse_str_list(&mut self) -> Result<Vec<String>, UiError> {
        let mut values = Vec::new();
        self.expect(Token::LBracket, "'['")?;
        if !matches!(self.peek(), Token::RBracket) {
            loop {
                values.push(self.expect_str()?);
                if self.eat_comma() {
                    continue;
                }
                break;
            }
        }
        self.expect(Token::RBracket, "']'")?;
        Ok(values)
    }

    fn parse_tracks(&mut self) -> Result<Vec<Track>, UiError> {
        let mut tracks = Vec::new();
        self.expect(Token::LBracket, "'['")?;
        if !matches!(self.peek(), Token::RBracket) {
            loop {
                tracks.push(self.parse_track()?);
                if self.eat_comma() {
                    continue;
                }
                break;
            }
        }
        self.expect(Token::RBracket, "']'")?;
        Ok(tracks)
    }

    fn parse_track(&mut self) -> Result<Track, UiError> {
        let (name, line) = self.expect_ident()?;
        self.expect(Token::LParen, "'(' setelah ukuran")?;
        let value = self.expect_num()?;
        self.expect(Token::RParen, "')' setelah ukuran")?;
        match name.as_str() {
            "tetap" if value > 0 => Ok(Track::Fixed(value)),
            "tetap" => Err(UiError::new(line, "tetap(n) membutuhkan n > 0")),
            "persen" if value <= 100 => Ok(Track::Percent(value as f64)),
            "persen" => Err(UiError::new(line, "persen(n) membutuhkan 0..100")),
            "isi" if value > 0 => Ok(Track::Fill(value as f64)),
            "isi" => Err(UiError::new(line, "isi(n) membutuhkan n > 0")),
            other => Err(UiError::new(
                line,
                format!(
                    "ukuran '{}' tidak dikenal (tetap/persen/isi)",
                    other
                ),
            )),
        }
    }

    fn parse_position(&mut self) -> Result<(usize, usize), UiError> {
        self.expect(Token::LParen, "'(' untuk pada")?;
        let kolom = self.expect_num()?;
        self.expect(Token::Comma, "',' di pada")?;
        let baris = self.expect_num()?;
        self.expect(Token::RParen, "')' setelah pada")?;
        if kolom == 0 || baris == 0 {
            return Err(UiError::new(
                self.peek_line(),
                "pada memakai koordinat 1-based (>= 1)",
            ));
        }
        Ok((kolom, baris))
    }

    fn parse_attr(&mut self, node: &mut UiNode, name: &str) -> Result<(), UiError> {
        match name {
            "peran" => node.role = self.expect_ident()?.0,
            "judul" => node.judul = Some(self.expect_str()?),
            "glif" => node.glif = Some(self.expect_str()?),
            "aksi" => node.aksi = Some(self.expect_str()?),
            "subjudul" => node.subjudul = Some(self.expect_str()?),
            "alamat" => node.alamat = Some(self.expect_str()?),
            "tombol" => node.tombol = self.parse_str_list()?,
            "keping" => node.keping = self.parse_str_list()?,
            "petunjuk" => node.petunjuk = self.parse_str_list()?,
            "bantuan" => node.bantuan = self.parse_str_list()?,
            "latar" => node.latar = Some(self.parse_color()?),
            "tinta" => node.tinta = Some(self.parse_color()?),
            "lebar" | "tinggi" | "tepi" | "celah" | "rentangbaris" | "rentangkolkolom" => {
                let value = self.expect_num()?;
                match name {
                    "lebar" if value == 0 => {
                        return Err(UiError::new(self.peek_line(), "lebar harus > 0"))
                    }
                    "tinggi" if value == 0 => {
                        return Err(UiError::new(self.peek_line(), "tinggi harus > 0"))
                    }
                    "rentangbaris" | "rentangkolkolom" if value == 0 => {
                        return Err(UiError::new(
                            self.peek_line(),
                            format!("{} harus >= 1", name),
                        ))
                    }
                    _ => {}
                }
                match name {
                    "lebar" => node.lebar = Some(value),
                    "tinggi" => node.tinggi = Some(value),
                    "tepi" => node.tepi = Some(value),
                    "celah" => node.celah = value,
                    "rentangbaris" => node.rentangbaris = value,
                    "rentangkolkolom" => node.rentangkolkolom = value,
                    _ => {}
                }
            }
            "kolom" => node.kolom = self.parse_tracks()?,
            "baris" => node.baris = self.parse_tracks()?,
            "pada" => node.pada = Some(self.parse_position()?),
            _ => unreachable!("parse_attr hanya dipanggil untuk atribut yang dikenal"),
        }
        Ok(())
    }

    fn parse_node(&mut self) -> Result<UiNode, UiError> {
        let (kind_token, line) = self.bump();
        let kind_name = match kind_token {
            Token::Ident(name) => name,
            other => {
                return Err(UiError::new(
                    line,
                    format!(
                        "diharapkan jenis simpul (layar/bilah/kisi/panel), menemukan {}",
                        token_label(&other)
                    ),
                ))
            }
        };
        let kind = NodeKind::from_name(&kind_name).ok_or_else(|| {
            UiError::new(
                line,
                format!(
                    "jenis '{}' tidak dikenal (layar/bilah/kisi/panel)",
                    kind_name
                ),
            )
        })?;
        let (id, id_line) = self.expect_ident()?;
        if !self.ids.insert(id.clone()) {
            return Err(UiError::new(
                id_line,
                format!("id '{}' sudah dipakai", id),
            ));
        }
        let mut node = UiNode::new(id, kind, line);
        loop {
            let token = self.peek().clone();
            match token {
                Token::LBrace => {
                    self.bump();
                    while !matches!(self.peek(), Token::RBrace | Token::Eof) {
                        node.children.push(self.parse_node()?);
                    }
                    self.expect(Token::RBrace, "'}' setelah blok")?;
                    if let Token::Ident(next) = self.peek() {
                        if is_attr_name(next) {
                            return Err(UiError::new(
                                self.peek_line(),
                                format!("atribut '{}' harus mendahului blok", next),
                            ));
                        }
                    }
                    break;
                }
                Token::Ident(name) if is_attr_name(&name) => {
                    self.bump();
                    self.parse_attr(&mut node, &name)?;
                }
                Token::Ident(name) if NodeKind::from_name(&name).is_some() => break,
                Token::RBrace | Token::Eof => break,
                other => {
                    return Err(UiError::new(
                        self.peek_line(),
                        format!(
                            "diharapkan atribut atau blok, menemukan {}",
                            token_label(&other)
                        ),
                    ))
                }
            }
        }
        Ok(node)
    }
}

fn is_attr_name(name: &str) -> bool {
    matches!(
        name,
        "peran"
            | "judul"
            | "glif"
            | "aksi"
            | "subjudul"
            | "alamat"
            | "tombol"
            | "keping"
            | "petunjuk"
            | "bantuan"
            | "latar"
            | "tinta"
            | "lebar"
            | "tinggi"
            | "tepi"
            | "kolom"
            | "baris"
            | "celah"
            | "pada"
            | "rentangbaris"
            | "rentangkolkolom"
    )
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

const BAR_ROLES: [&str; 6] = ["judul", "berkas", "alamat", "alat", "masukan", "status"];
const PANEL_ROLES: [&str; 5] = ["katalog", "sumber", "peta", "catatan", "sintaks"];

fn validate(root: &UiNode) -> Result<(), UiError> {
    let mut roles: HashMap<String, usize> = HashMap::new();
    let mut kisi_count = 0usize;
    validate_node(root, &mut roles, &mut kisi_count)
}

fn validate_node(
    node: &UiNode,
    roles: &mut HashMap<String, usize>,
    kisi_count: &mut usize,
) -> Result<(), UiError> {
    if !node.role.is_empty() {
        let allowed = match node.kind {
            NodeKind::Bilah => BAR_ROLES.contains(&node.role.as_str()),
            NodeKind::Panel => PANEL_ROLES.contains(&node.role.as_str()),
            _ => true,
        };
        if !allowed {
            return Err(UiError::new(
                node.line,
                format!(
                    "peran '{}' tidak cocok untuk {}",
                    node.role,
                    node.kind.name()
                ),
            ));
        }
        if roles.insert(node.role.clone(), node.line).is_some() {
            return Err(UiError::new(
                node.line,
                format!("peran '{}' sudah dipakai", node.role),
            ));
        }
    }
    for child in &node.children {
        check_placement(node, child)?;
        match node.kind {
            NodeKind::Layar => match child.kind {
                NodeKind::Bilah => {}
                NodeKind::Kisi => {
                    *kisi_count += 1;
                    if *kisi_count > 1 {
                        return Err(UiError::new(
                            child.line,
                            "layar hanya boleh punya satu kisi",
                        ));
                    }
                }
                _ => {
                    return Err(UiError::new(
                        child.line,
                        format!("layar tidak boleh berisi '{}'", child.kind.name()),
                    ))
                }
            },
            NodeKind::Kisi => {
                if child.kind != NodeKind::Panel {
                    return Err(UiError::new(
                        child.line,
                        format!("kisi hanya boleh berisi panel, bukan '{}'", child.kind.name()),
                    ));
                }
            }
            NodeKind::Bilah | NodeKind::Panel => {
                return Err(UiError::new(
                    child.line,
                    format!("{} tidak boleh punya anak", node.kind.name()),
                ))
            }
        }
        validate_node(child, roles, kisi_count)?;
    }
    Ok(())
}

fn check_placement(parent: &UiNode, child: &UiNode) -> Result<(), UiError> {
    let (kolom, baris) = match child.pada {
        Some(position) => position,
        None => return Ok(()),
    };
    if kolom == 0 || baris == 0 {
        return Err(UiError::new(
            child.line,
            "pada memakai koordinat 1-based (>= 1)",
        ));
    }
    if !parent.kolom.is_empty() && kolom > parent.kolom.len() {
        return Err(UiError::new(
            child.line,
            format!(
                "pada kolom {} melebihi {} kolom kisi",
                kolom,
                parent.kolom.len()
            ),
        ));
    }
    if !parent.baris.is_empty() && baris > parent.baris.len() {
        return Err(UiError::new(
            child.line,
            format!(
                "pada baris {} melebihi {} baris kisi",
                baris,
                parent.baris.len()
            ),
        ));
    }
    if !parent.kolom.is_empty()
        && kolom + child.rentangkolkolom.saturating_sub(1) > parent.kolom.len()
    {
        return Err(UiError::new(
            child.line,
            "rentangkolkolom melewati tepi kisi",
        ));
    }
    if !parent.baris.is_empty()
        && baris + child.rentangbaris.saturating_sub(1) > parent.baris.len()
    {
        return Err(UiError::new(child.line, "rentangbaris melewati tepi kisi"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Public constructors
// ---------------------------------------------------------------------------

/// Parse a document and remember where it came from.
pub fn parse_named(source: &str, name: &str) -> Result<Document, UiError> {
    let tokens = lex(source)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        palette: Vec::new(),
        ids: HashSet::new(),
    };
    if let Token::Ident(name) = parser.peek() {
        if name.as_str() == "palet" {
            parser.parse_palette()?;
        }
    }
    let root = parser.parse_node()?;
    if root.kind != NodeKind::Layar {
        return Err(UiError::new(root.line, "akar dokumen harus 'layar'"));
    }
    if !matches!(parser.peek(), Token::Eof) {
        return Err(UiError::new(
            parser.peek_line(),
            "hanya satu akar 'layar' yang diperbolehkan",
        ));
    }
    validate(&root)?;
    Ok(Document {
        name: name.to_string(),
        palette: parser.palette,
        root,
    })
}

/// Load an interface document from `path`, or parse the embedded fallback.
pub fn load(
    path: Option<&str>,
    fallback: &'static str,
    fallback_name: &'static str,
) -> Result<Document, UiError> {
    match path {
        Some(path) => {
            let source = fs::read_to_string(path).map_err(|error| {
                UiError::new(0, format!("tidak dapat membaca '{}': {}", path, error))
            })?;
            parse_named(&source, path)
        }
        None => parse_named(fallback, fallback_name),
    }
}

/// Find an on-disk interface document next to the executable or in the
/// current directory.  This lets `界面文档/*.fthui` be edited without rebuilding,
/// while the embedded copy still keeps the binary self-contained elsewhere.
pub fn discover(relative: &str) -> Option<String> {
    let direct = std::path::Path::new(relative);
    if direct.is_file() {
        return Some(relative.to_string());
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            let candidate = directory.join(relative);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Parse a document without a file name (used by tests and the REPL surface).
pub fn parse(source: &str) -> Result<Document, UiError> {
    parse_named(source, "memori")
}
