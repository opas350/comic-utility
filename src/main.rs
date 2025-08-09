use clap::Parser;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Comic files organizer
#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Args {
    /// Path to the folder containing comic files
    #[arg(value_name = "FOLDER")]
    folder_path: PathBuf,

    /// Show file count for each directory
    #[arg(short, long)]
    count: bool,

    /// Volume number (kept for backward compatibility with existing features)
    #[arg(short, long)]
    vol: u16,

    /// Update archives: rename .cbr->.rar, .cbz->.zip, extract, modify ComicInfo.xml <Volume> by appending this string, and repack
    #[arg(long, value_name = "SUFFIX")]
    update_archives: Option<String>,
}

fn count_files_in_dir(path: &Path) -> std::io::Result<usize> {
    Ok(fs::read_dir(path)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_file())
        .count())
}

fn show_directory_counts(folder_path: &Path) -> std::io::Result<()> {
    println!("\nDirectory File Counts:");
    println!("---------------------");

    let mut total_count = 0;
    for entry in fs::read_dir(folder_path)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_dir() {
            let count = count_files_in_dir(&path)?;
            total_count += count;
            println!(
                "{}: {} files",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("Unknown"),
                count
            );
        }
    }
    println!("---------------------");
    println!("Total: {} files", total_count);
    Ok(())
}

fn extract_series_info(filename: &str) -> Option<String> {
    // This regex will match series names followed by a number and optional year in parentheses
    // For example: "New Mutants (2019) 005" -> "New Mutants (2019)"
    let re = Regex::new(r"(.*?)(?:\s*#?\d+)?\s*(\(\d{4}\))").unwrap();
    let x = re.captures(filename).map(|caps| {
        format!(
            "{} {}",
            caps.get(1).map_or("", |m| m.as_str().trim()),
            caps.get(2).map_or("", |m| m.as_str())
        )
        .trim()
        .to_string()
    });
    x
}

fn organize_comics(folder_path: &Path) -> std::io::Result<()> {
    let mut series_map: HashMap<String, Vec<PathBuf>> = HashMap::new();

    // Read all entries in the directory
    for entry in fs::read_dir(folder_path)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_file() {
            if let Some(filename) = path.file_name().and_then(|n| n.to_str()) {
                if let Some(series_name) = extract_series_info(filename) {
                    series_map
                        .entry(series_name)
                        .or_insert_with(Vec::new)
                        .push(path.clone());
                }
            }
        }
    }

    // Create folders and move files
    for (series_name, files) in series_map {
        // Create the series directory
        let series_dir = folder_path.join(&series_name);
        fs::create_dir_all(&series_dir)?;

        println!("Moving files for series: {}", series_name);

        // Move each file to its new location
        for file_path in files {
            if let Some(filename) = file_path.file_name() {
                let new_path = series_dir.join(filename);
                println!("  Moving: {} -> {}", file_path.display(), new_path.display());
                fs::rename(&file_path, &new_path)?;
            }
        }
    }

    Ok(())
}

// Add these helpers near your other utilities
fn unique_dest_path(parent: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let mut candidate = parent.join(name);
    if !candidate.exists() {
        return candidate;
    }

    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("item");
    let ext = Path::new(name).extension().and_then(|e| e.to_str());

    let mut i = 1usize;
    loop {
        let new_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        candidate = parent.join(new_name);
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

// Hoist content if the extract_dir contains a single subdirectory and no files.
// Repeats until files are present at the root or multiple entries exist.
fn hoist_single_root_dir(extract_dir: &Path) -> io::Result<()> {
    loop {
        let mut entries = Vec::new();
        for e in fs::read_dir(extract_dir)? {
            entries.push(e?.path());
        }

        let mut dirs = Vec::new();
        let mut files = 0usize;
        for p in &entries {
            if p.is_dir() {
                dirs.push(p.clone());
            } else {
                files += 1;
            }
        }

        // Stop if we already have files at root, or zero/ more than one top entries
        if files > 0 || entries.is_empty() || dirs.len() != 1 {
            break;
        }

        // Exactly one directory and no files -> hoist its contents
        let subdir = &dirs[0];
        for e in fs::read_dir(subdir)? {
            let p = e?.path();
            let name = p.file_name().unwrap();
            let dest = unique_dest_path(extract_dir, name);
            fs::rename(&p, &dest)?;
        }
        // Remove the now-empty subdir
        let _ = fs::remove_dir(subdir);
        // Loop again in case of multiple nested single directories
    }
    Ok(())
}

// ---- New functionality below ----

fn has_cmd_on_path(cmd: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "where", cmd])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new("sh")
            .arg("-c")
            .arg(format!("command -v {}", cmd))
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

fn rename_extensions(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let new_ext = match ext.as_str() {
            "cbr" => Some("rar"),
            "cbz" => Some("zip"),
            _ => None,
        };
        if let Some(ne) = new_ext {
            let mut new_path = path.clone();
            new_path.set_extension(ne);
            if new_path != path {
                println!("Renaming: {} -> {}", path.display(), new_path.display());
                fs::rename(&path, &new_path)?;
            }
        }
    }
    Ok(())
}

fn run_7z_extract(archive: &Path, out_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    let status = Command::new("7z")
        .args([
            "x",
            "-y",
            archive
                .as_os_str()
                .to_str()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad path"))?,
            &format!("-o{}", out_dir.display()),
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("7z extract failed for {}", archive.display()),
        ));
    }
    Ok(())
}

fn run_7z_zip_create(zip_path: &Path, src_dir: &Path) -> io::Result<()> {
    // 7z a -tzip <zip_path> .   (run in src_dir)
    let status = Command::new("7z")
        .current_dir(src_dir)
        .args([
            "a",
            "-tzip",
            zip_path
                .as_os_str()
                .to_str()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad path"))?,
            ".",
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("7z zip create failed for {}", zip_path.display()),
        ));
    }
    Ok(())
}

fn run_rar_create(rar_path: &Path, src_dir: &Path) -> io::Result<()> {
    // Requires WinRAR's rar.exe on PATH
    // rar a -ep1 <rar_path> *   (run in src_dir)
    if !has_cmd_on_path("rar") {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "rar.exe not found on PATH; cannot create .rar",
        ));
    }
    let status = Command::new("rar")
        .current_dir(src_dir)
        .args([
            "a",
            "-ep1",
            rar_path
                .as_os_str()
                .to_str()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad path"))?,
            "*",
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("rar create failed for {}", rar_path.display()),
        ));
    }
    Ok(())
}

fn read_to_string_if_exists(p: &Path) -> io::Result<Option<String>> {
    if p.exists() {
        let mut s = String::new();
        fs::File::open(p)?.read_to_string(&mut s)?;
        Ok(Some(s))
    } else {
        Ok(None)
    }
}

fn write_string(p: &Path, content: &str) -> io::Result<()> {
    let mut f = fs::File::create(p)?;
    f.write_all(content.as_bytes())
}

fn append_to_volume_tag(xml: &str, suffix: &str) -> Option<String> {
    // Try to find <Volume>...</Volume> and append the suffix inside the tag content.
    // Keeps it simple; not a full XML parser.
    let start_tag = "<Volume>";
    let end_tag = "</Volume>";
    if let (Some(start_idx), Some(end_idx)) = (xml.find(start_tag), xml.find(end_tag)) {
        if end_idx > start_idx {
            let content_start = start_idx + start_tag.len();
            let mut new_xml = String::with_capacity(xml.len() + suffix.len());
            new_xml.push_str(&xml[..content_start]);
            new_xml.push_str(&format!("{}{}", &xml[content_start..end_idx], suffix));
            new_xml.push_str(&xml[end_idx..]);
            return Some(new_xml);
        }
    }
    None
}

// Add this new helper (you can place it near the other XML helpers)
fn set_volume_tag(xml: &str, value: &str) -> String {
    // Replace existing <Volume>...</Volume> (case-insensitive, dot matches newline)
    let re_vol = Regex::new("(?is)<Volume>.*?</Volume>").unwrap();
    if re_vol.is_match(xml) {
        return re_vol
            .replace_all(xml, format!("<Volume>{}</Volume>", value))
            .to_string();
    }

    // Try inserting before </ComicInfo> if present (common root for ComicInfo.xml)
    let re_root_end = Regex::new("(?i)</ComicInfo>").unwrap();
    if re_root_end.is_match(xml) {
        return re_root_end
            .replace(
                xml,
                format!("<Volume>{}</Volume></ComicInfo>", value),
            )
            .to_string();
    }

    // Fallback: append at the end
    format!("{}<Volume>{}</Volume>", xml, value)
}

fn find_comicinfo_paths(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    fn walk(dir: &Path, acc: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let p = entry.path();
            if p.is_dir() {
                walk(&p, acc)?;
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.eq_ignore_ascii_case("ComicInfo.xml"))
                .unwrap_or(false)
            {
                acc.push(p);
            }
        }
        Ok(())
    }
    walk(root, &mut found)?;
    Ok(found)
}

fn safe_file_stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archive")
        .to_string()
}

fn process_archives(folder_path: &Path, vol_suffix: &str) -> io::Result<()> {
    if !has_cmd_on_path("7z") {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "7z not found on PATH. Please install 7-Zip and ensure `7z` is available.",
        ));
    }

    // 1) Rename .cbr -> .rar, .cbz -> .zip
    rename_extensions(folder_path)?;

    // Ensure output folder for RARs
    let rar_out_dir = folder_path.join("rar");
    fs::create_dir_all(&rar_out_dir)?;

    // Workspace for extraction
    let work_dir = folder_path.join(".work");
    fs::create_dir_all(&work_dir)?;

    // 2) For each .rar/.zip: extract, update ComicInfo.xml, and re-pack
    for entry in fs::read_dir(folder_path)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext != "rar" && ext != "zip" {
            continue;
        }

        let stem = safe_file_stem(&path);
        let extract_dir = work_dir.join(&stem);
        if extract_dir.exists() {
            fs::remove_dir_all(&extract_dir).ok();
        }
        println!("Extracting {} -> {}", path.display(), extract_dir.display());
        run_7z_extract(&path, &extract_dir)?;
        // NEW: hoist files from a single nested folder to the extraction root
        hoist_single_root_dir(&extract_dir)?;

        // Hoist content from single-dir archives
        hoist_single_root_dir(&extract_dir)?;

        // 3) Find ComicInfo.xml and update
        let comicinfo_files = find_comicinfo_paths(&extract_dir)?;
        if comicinfo_files.is_empty() {
            println!("  ComicInfo.xml not found in {}", path.display());
        } else {
            for ci in comicinfo_files {
                println!("  Updating {}", ci.display());
                if let Some(xml) = read_to_string_if_exists(&ci)? {
                    // Overwrite if exists, otherwise insert a new <Volume>
                    let updated = set_volume_tag(&xml, vol_suffix);
                    write_string(&ci, &updated)?;
                }
            }
        }

        // 4) Re-pack
        match ext.as_str() {
            "zip" => {
                // Recreate as .cbz (ZIP format, comic-book extension)
                let new_cbz_path = folder_path.join(format!("{}.cbz", stem));
                run_7z_zip_create(&new_cbz_path, &extract_dir)?;
                // Remove the original .zip now that we have the new .cbz
                let _ = fs::remove_file(&path);
                println!("  Repacked ZIP as CBZ: {}", new_cbz_path.display());
            }
            "rar" => {
                // Create .cbr (same RAR format, different extension) and move to rar/ folder
                let new_cbr_path = rar_out_dir.join(format!("{}.cbr", stem));
                match run_rar_create(&new_cbr_path, &extract_dir) {
                    Ok(_) => {
                        println!("  Repacked RAR as CBR: {}", new_cbr_path.display());
                        // Optionally, remove original archive now that new one exists
                        let _ = fs::remove_file(&path);
                    }
                    Err(e) => {
                        eprintln!(
                            "  Warning: {}. Leaving extracted content at {}. Original archive unchanged: {}",
                            e,
                            extract_dir.display(),
                            path.display()
                        );
                        // Still move original .rar to rar folder for organization
                        let moved = rar_out_dir.join(path.file_name().unwrap());
                        let _ = fs::rename(&path, &moved);
                    }
                }
            }
            _ => {}
        }

        // 5) Cleanup extracted dir
        // If you want to keep extracted content, comment out the next line
        fs::remove_dir_all(&extract_dir).ok();
    }

    Ok(())
}

fn unzip_file() {}

fn main() {
    let args = Args::parse();

    if !args.folder_path.exists() {
        eprintln!("Error: The specified path does not exist");
        std::process::exit(1);
    }

    if !args.folder_path.is_dir() {
        eprintln!("Error: The specified path is not a directory");
        std::process::exit(1);
    }

    println!("Processing folder: {}", args.folder_path.display());

    if let Some(suffix) = &args.update_archives {
        match process_archives(&args.folder_path, suffix) {
            Ok(_) => println!("Archives processed successfully."),
            Err(e) => {
                eprintln!("Error processing archives: {}", e);
                std::process::exit(1);
            }
        }
        return;
    }

    if args.count {
        if let Err(e) = show_directory_counts(&args.folder_path) {
            eprintln!("Error counting files: {}", e);
            std::process::exit(1);
        }
    } else {
        match organize_comics(&args.folder_path) {
            Ok(_) => println!("Successfully organized comics into series folders!"),
            Err(e) => {
                eprintln!("Error organizing comics: {}", e);
                std::process::exit(1);
            }
        }
    }
}