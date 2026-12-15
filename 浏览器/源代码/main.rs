// Fathom Atlas — peramban untuk bahasa Fathom.
//
// Biner ini hanya berisi peramban: dokumen antarmuka fthui, tata letak,
// renderer ANSI, dan renderer piksel. Bahasa Fathom sendiri dijalankan oleh
// penerjemah C `fathomc`; modul `interp` memanggilnya sebagai proses lokal.

mod gfx;
mod interp;
mod tui;
mod ui_lang;

use std::env;
use std::process;

fn usage() {
    println!("Fathom Atlas — peramban bahasa Fathom");
    println!();
    println!("penggunaan:");
    println!("  fathom                     masuk peramban terminal");
    println!("  fathom ui [--dump]        peramban terminal (bawaan)");
    println!("  fathom browser            buka jendela peramban grafis");
    println!("  fathom render --out F.ppm gambar satu bingkai tanpa jendela");
    println!("  fathom --help             tampilkan bantuan ini");
    println!();
    println!("contoh:");
    println!("  ./浏览器/可执行/fathom ui --dump --width 100 --height 32");
    println!("  ./浏览器/可执行/fathom browser --ui 浏览器/界面文档/图形界面.fthui");
    println!("  ./浏览器/可执行/fathom render --out frame.ppm --width 900 --height 620");
    println!("  ./浏览器/可执行/fathom render --out after.ppm --keys 'jalankan\\n'");
    println!();
    println!("peramban memanggil 解释器/可执行/fathomc; setel FATHOMC bila letaknya lain.");
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        None => tui::run(&[]),
        Some("ui") => tui::run(&args[2..]),
        Some("-h") | Some("--help") | Some("help") => {
            usage();
            0
        }
        Some("browser") | Some("render") => tui::browser::command(&args[2..]),
        Some(other) => {
            eprintln!("Fathom error [line 1]: perintah tak dikenal '{}'", other);
            usage();
            1
        }
    };
    process::exit(code);
}
