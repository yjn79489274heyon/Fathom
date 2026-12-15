//! Jembatan ke penerjemah C (`fathomc`).
//!
//! Peramban tidak memuat mesin bahasa sendiri. Setiap kali sumber dijalankan
//! atau graf dibaca, modul ini memanggil biner `fathomc` sebagai proses
//! terpisah dan membaca keluarannya. Dengan begitu hanya ada satu penerjemah
//! bahasa Fathom di dalam paket ini, dan peramban tetap menjadi klien biasa.

use std::env;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Satu graf yang dikembalikan oleh `fathomc --graphs`.
#[derive(Clone, Debug)]
pub struct Graph {
    pub name: String,
    pub nodes: Vec<String>,
    pub edges: Vec<(String, String)>,
}

/// Kesalahan bahasa dengan nomor baris, sama seperti yang dicetak `fathomc`.
#[derive(Clone, Debug)]
pub struct LangError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for LangError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fathom error [line {}]: {}", self.line, self.message)
    }
}

impl std::error::Error for LangError {}

fn is_file(path: &Path) -> bool {
    path.is_file()
}

/// Cari `fathomc` di beberapa lokasi yang masuk akal untuk paket ini.
pub fn locate() -> Result<PathBuf, String> {
    if let Ok(raw) = env::var("FATHOMC") {
        let path = PathBuf::from(&raw);
        if is_file(&path) {
            return Ok(path);
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(executable) = env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join("fathomc"));
            candidates.push(directory.join("../fathomc"));
            candidates.push(directory.join("../../fathomc"));
            candidates.push(directory.join("../../解释器/可执行/fathomc"));
            candidates.push(directory.join("../../../解释器/可执行/fathomc"));
        }
    }
    candidates.push(PathBuf::from("fathomc"));
    candidates.push(PathBuf::from("解释器/可执行/fathomc"));
    candidates.push(PathBuf::from("../解释器/可执行/fathomc"));
    candidates.push(PathBuf::from("../../解释器/可执行/fathomc"));

    for candidate in candidates {
        if is_file(&candidate) {
            return Ok(candidate);
        }
    }

    if let Ok(path) = env::var("PATH") {
        for directory in path.split(':') {
            let candidate = Path::new(directory).join("fathomc");
            if is_file(&candidate) {
                return Ok(candidate);
            }
        }
    }

    Err("tidak menemukan biner fathomc; letakkan di 解释器/可执行/ atau setel FATHOMC".to_string())
}

fn invoke(arguments: &[&str], source: &str) -> Result<std::process::Output, String> {
    let executable = locate()?;
    let mut child = Command::new(&executable)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("tidak dapat menjalankan {}: {}", executable.display(), error))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(source.as_bytes())
            .map_err(|error| format!("tidak dapat mengirim sumber ke fathomc: {}", error))?;
    }

    child
        .wait_with_output()
        .map_err(|error| format!("fathomc tidak selesai: {}", error))
}

fn language_error(stderr: &str) -> LangError {
    let text = stderr.trim_end();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Fathom error [line ") {
            if let Some((number, message)) = rest.split_once("]: ") {
                if let Ok(line_number) = number.parse::<usize>() {
                    return LangError {
                        line: line_number,
                        message: message.to_string(),
                    };
                }
            }
        }
    }
    LangError {
        line: 1,
        message: if text.is_empty() {
            "fathomc keluar tanpa pesan".to_string()
        } else {
            text.to_string()
        },
    }
}

/// Jalankan satu program dan kembalikan stdout-nya.
pub fn run(source: &str) -> Result<String, LangError> {
    match invoke(&["--run-stdin"], source) {
        Ok(output) => {
            if output.status.success() {
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            } else {
                Err(language_error(&String::from_utf8_lossy(&output.stderr)))
            }
        }
        Err(message) => Err(LangError { line: 1, message }),
    }
}

/// Baca deklarasi graf dari sumber tanpa menjalankan sisa program.
pub fn graphs(source: &str) -> Result<Vec<Graph>, LangError> {
    let output = match invoke(&["--graphs"], source) {
        Ok(output) => output,
        Err(message) => return Err(LangError { line: 1, message }),
    };
    if !output.status.success() {
        return Err(language_error(&String::from_utf8_lossy(&output.stderr)));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let value = parse_json(&text).map_err(|message| LangError {
        line: 1,
        message: format!("balasan graf tidak valid: {}", message),
    })?;
    let root = value.as_object().ok_or_else(|| LangError {
        line: 1,
        message: "balasan graf bukan objek".to_string(),
    })?;

    if let Some(ok) = root.get("ok") {
        if !ok.as_bool().unwrap_or(false) {
            let message = root
                .get("error")
                .and_then(|value| value.as_string())
                .unwrap_or("gagal membaca graf");
            return Err(LangError {
                line: 1,
                message: message.to_string(),
            });
        }
    }

    let list = root
        .get("graphs")
        .and_then(|value| value.as_array())
        .ok_or_else(|| LangError {
            line: 1,
            message: "balasan tidak memuat daftar graf".to_string(),
        })?;

    let mut graphs = Vec::new();
    for item in list {
        let object = item.as_object().ok_or_else(|| LangError {
            line: 1,
            message: "satu graf bukan objek".to_string(),
        })?;
        let name = object
            .get("name")
            .and_then(|value| value.as_string())
            .unwrap_or("")
            .to_string();
        let nodes = object
            .get("nodes")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|value| value.as_string().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut edges = Vec::new();
        if let Some(items) = object.get("edges").and_then(|value| value.as_array()) {
            for edge in items {
                if let Some(pair) = edge.as_array() {
                    if pair.len() == 2 {
                        if let (Some(from), Some(to)) =
                            (pair[0].as_string(), pair[1].as_string())
                        {
                            edges.push((from.to_string(), to.to_string()));
                        }
                    }
                }
            }
        }
        graphs.push(Graph { name, nodes, edges });
    }
    Ok(graphs)
}

// ---------------------------------------------------------------------------
// JSON minimal, cukup untuk balasan `fathomc --graphs`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    #[allow(dead_code)]
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn as_string(&self) -> Option<&str> {
        match self {
            Json::String(value) => Some(value),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<JsonObject<'_>> {
        match self {
            Json::Object(entries) => Some(JsonObject { entries }),
            _ => None,
        }
    }
}

struct JsonObject<'a> {
    entries: &'a [(String, Json)],
}

impl<'a> JsonObject<'a> {
    fn get(&self, key: &str) -> Option<&'a Json> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }
}

fn parse_json(text: &str) -> Result<Json, String> {
    let mut parser = JsonParser {
        bytes: text.as_bytes(),
        index: 0,
    };
    parser.skip_space();
    let value = parser.value()?;
    parser.skip_space();
    if parser.index != parser.bytes.len() {
        return Err(format!("ada sisa masukan pada byte {}", parser.index));
    }
    Ok(value)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.index).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.index += 1;
        Some(byte)
    }

    fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r' {
                self.index += 1;
            } else {
                break;
            }
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_space();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => {
                self.literal("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.literal("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.literal("null")?;
                Ok(Json::Null)
            }
            Some(byte) if byte == b'-' || byte.is_ascii_digit() => self.number(),
            Some(byte) => Err(format!("karakter tak terduga '{}'", byte as char)),
            None => Err("masukan habis".to_string()),
        }
    }

    fn literal(&mut self, word: &str) -> Result<(), String> {
        if self.bytes[self.index..].starts_with(word.as_bytes()) {
            self.index += word.len();
            Ok(())
        } else {
            Err(format!("diharapkan '{}'", word))
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.index += 1;
        let mut entries = Vec::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.index += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_space();
            let key = self.string()?;
            self.skip_space();
            if self.next() != Some(b':') {
                return Err("diharapkan ':'".to_string());
            }
            let value = self.value()?;
            entries.push((key, value));
            self.skip_space();
            match self.next() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => return Err("diharapkan ',' atau '}'".to_string()),
            }
        }
        Ok(Json::Object(entries))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.index += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.index += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.next() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => return Err("diharapkan ',' atau ']'".to_string()),
            }
        }
        Ok(Json::Array(items))
    }

    fn string(&mut self) -> Result<String, String> {
        if self.next() != Some(b'"') {
            return Err("diharapkan string".to_string());
        }
        let mut out = String::new();
        loop {
            match self.next() {
                Some(b'"') => return Ok(out),
                Some(b'\\') => match self.next() {
                    Some(b'"') => out.push('"'),
                    Some(b'\\') => out.push('\\'),
                    Some(b'/') => out.push('/'),
                    Some(b'b') => out.push('\u{0008}'),
                    Some(b'f') => out.push('\u{000c}'),
                    Some(b'n') => out.push('\n'),
                    Some(b'r') => out.push('\r'),
                    Some(b't') => out.push('\t'),
                    Some(b'u') => {
                        let mut code = 0u32;
                        for _ in 0..4 {
                            let digit = self.next().ok_or("escape \\u terpotong")?;
                            let value = (digit as char)
                                .to_digit(16)
                                .ok_or("escape \\u tidak valid")?;
                            code = code * 16 + value;
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    _ => return Err("escape tidak dikenal".to_string()),
                },
                Some(byte) => {
                    if byte < 0x80 {
                        out.push(byte as char);
                    } else {
                        let start = self.index - 1;
                        let width = utf8_width(byte);
                        let end = start + width;
                        if end > self.bytes.len() {
                            return Err("UTF-8 terpotong".to_string());
                        }
                        let chunk = std::str::from_utf8(&self.bytes[start..end])
                            .map_err(|_| "UTF-8 tidak valid".to_string())?;
                        out.push_str(chunk);
                        self.index = end;
                    }
                }
                None => return Err("string tidak ditutup".to_string()),
            }
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.index;
        if self.peek() == Some(b'-') {
            self.index += 1;
        }
        while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
            self.index += 1;
        }
        if self.peek() == Some(b'.') {
            self.index += 1;
            while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
                self.index += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.index += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.index += 1;
            }
            while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
                self.index += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.index])
            .map_err(|_| "angka tidak valid".to_string())?;
        text.parse::<f64>()
            .map(Json::Number)
            .map_err(|_| "angka tidak valid".to_string())
    }
}

fn utf8_width(first: u8) -> usize {
    if first & 0x80 == 0 {
        1
    } else if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else if first & 0xF8 == 0xF0 {
        4
    } else {
        1
    }
}
