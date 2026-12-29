use std::process::Command;

// Иконка трея встраивается в exe как win32-ресурс. embed-resource на gnu-тулчейне капризен
// (ищет голый "windres" в PATH и молча падает под cargo), поэтому вызываем windres напрямую
// и линкуем результат сами — та же механика, что у embed-resource для rustc >= 1.50.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let out_file = format!(r"{}\libicon.a", out_dir);

    let candidates = [
        r"D:\AI\Qwen4\vendor\binutils\mingw64\bin\windres.exe".to_string(),
        "windres".to_string(),
        "x86_64-w64-mingw32-windres".to_string(),
    ];
    let mut compiled = false;
    for windres in &candidates {
        let status = Command::new(windres)
            .args(["--input", "icon.rc", "--output-format=coff", "--target", "pe-x86-64", "--output", &out_file, "--include-dir", &out_dir])
            .status();
        match status {
            Ok(st) if st.success() => {
                compiled = true;
                break;
            }
            Ok(st) => eprintln!("windres ({windres}) failed: {st}"),
            Err(e) => eprintln!("windres ({windres}) spawn: {e}"),
        }
    }
    if compiled {
        println!("cargo:rustc-link-arg-bins={out_file}");
    } else {
        // без иконки трей не встанет, но приложение соберётся — лучше заметная ошибка в логе, чем молчание
        eprintln!("WARNING: tray icon resource NOT linked");
    }
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=icon.ico");
}
