use serde::{Deserialize, Serialize};

pub const FILE_CATEGORY_COUNT: usize = 10;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    Videos = 0,
    Images = 1,
    Audio = 2,
    Archives = 3,
    DiskAndVmImages = 4,
    AppsAndLibraries = 5,
    Documents = 6,
    CodeAndData = 7,
    SystemAndLogs = 8,
    Other = 9,
}

pub const ALL_FILE_CATEGORIES: [FileCategory; FILE_CATEGORY_COUNT] = [
    FileCategory::Videos,
    FileCategory::Images,
    FileCategory::Audio,
    FileCategory::Archives,
    FileCategory::DiskAndVmImages,
    FileCategory::AppsAndLibraries,
    FileCategory::Documents,
    FileCategory::CodeAndData,
    FileCategory::SystemAndLogs,
    FileCategory::Other,
];

impl FileCategory {
    pub const fn as_index(self) -> usize {
        self as usize
    }

    pub const fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::Videos),
            1 => Some(Self::Images),
            2 => Some(Self::Audio),
            3 => Some(Self::Archives),
            4 => Some(Self::DiskAndVmImages),
            5 => Some(Self::AppsAndLibraries),
            6 => Some(Self::Documents),
            7 => Some(Self::CodeAndData),
            8 => Some(Self::SystemAndLogs),
            9 => Some(Self::Other),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Videos => "Videos",
            Self::Images => "Images",
            Self::Audio => "Audio",
            Self::Archives => "Archives & Packages",
            Self::DiskAndVmImages => "Disk & VM Images",
            Self::AppsAndLibraries => "Apps & Libraries",
            Self::Documents => "Documents",
            Self::CodeAndData => "Code & Data",
            Self::SystemAndLogs => "System & Logs",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryStats {
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub files_count: u64,
}

impl CategoryStats {
    pub fn add_file(&mut self, allocated_bytes: u64, logical_bytes: u64) {
        self.allocated_bytes = self.allocated_bytes.saturating_add(allocated_bytes);
        self.logical_bytes = self.logical_bytes.saturating_add(logical_bytes);
        self.files_count = self.files_count.saturating_add(1);
    }

    pub fn add_stats(&mut self, other: Self) {
        self.allocated_bytes = self.allocated_bytes.saturating_add(other.allocated_bytes);
        self.logical_bytes = self.logical_bytes.saturating_add(other.logical_bytes);
        self.files_count = self.files_count.saturating_add(other.files_count);
    }
}

/// Extracts a normalized lowercase file extension (without dot) when present and short ASCII.
pub fn extract_lowercase_extension(file_name: &str) -> Option<String> {
    let trimmed = file_name.trim_end_matches('.');
    let dot_idx = trimmed.rfind('.')?;
    if dot_idx == 0 || dot_idx + 1 >= trimmed.len() {
        return None;
    }
    let ext = &trimmed[dot_idx + 1..];
    if ext.len() > 16
        || !ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
    {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// Classifies a file name into a `FileCategory` in O(1) without heap allocations.
pub fn classify_file_name(file_name: &str) -> FileCategory {
    if file_name.eq_ignore_ascii_case("pagefile.sys")
        || file_name.eq_ignore_ascii_case("hiberfil.sys")
        || file_name.eq_ignore_ascii_case("swapfile.sys")
        || file_name.eq_ignore_ascii_case("dumpstack.log")
        || file_name.eq_ignore_ascii_case("dumpstack.log.tmp")
    {
        return FileCategory::SystemAndLogs;
    }

    let trimmed = file_name.trim_end_matches('.');
    let Some(dot_idx) = trimmed.rfind('.') else {
        return FileCategory::Other;
    };
    if dot_idx == 0 || dot_idx + 1 >= trimmed.len() {
        return FileCategory::Other;
    }

    let raw_ext = &trimmed[dot_idx + 1..];
    if raw_ext.len() > 16 || !raw_ext.is_ascii() {
        return FileCategory::Other;
    }

    let mut lower_buf = [0u8; 16];
    for (dst, src) in lower_buf.iter_mut().zip(raw_ext.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    let Ok(ext) = std::str::from_utf8(&lower_buf[..raw_ext.len()]) else {
        return FileCategory::Other;
    };

    match ext {
        // Videos
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "3gp"
        | "m2ts" | "mts" | "vob" | "ogv" => FileCategory::Videos,

        // Images
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "svg" | "ico"
        | "heic" | "heif" | "avif" | "raw" | "cr2" | "nef" | "arw" | "dng" | "psd" | "xcf"
        | "dds" | "tga" | "exr" => FileCategory::Images,

        // Audio
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "opus" | "m4a" | "wma" | "aiff" | "alac"
        | "mid" | "midi" => FileCategory::Audio,

        // Archives & Packages
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "lz4" | "cab"
        | "nupkg" | "snupkg" | "vsix" | "whl" | "jar" | "war" | "deb" | "rpm" => {
            FileCategory::Archives
        }

        // Disk & VM Images
        "iso" | "vhdx" | "vhd" | "vmdk" | "vdi" | "qcow2" | "ova" | "ovf" | "wim" | "esd"
        | "swm" | "img" | "dmg" | "toast" => FileCategory::DiskAndVmImages,

        // Apps, Game Archives & Binary Libraries
        "exe" | "dll" | "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "sys" | "drv"
        | "ocx" | "cpl" | "scr" | "pdb" | "lib" | "a" | "so" | "dylib" | "wasm" | "pak"
        | "ucas" | "utoc" | "cas" | "vpk" | "ba2" | "bsa" | "rpf" | "wad" | "xvc" => {
            FileCategory::AppsAndLibraries
        }

        // Documents
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "txt" | "md" | "markdown" | "rtf" | "epub" | "mobi" | "one" | "chm" => {
            FileCategory::Documents
        }

        // Code & Structured Data
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "pyc" | "go" | "c" | "cc"
        | "cpp" | "cxx" | "h" | "hpp" | "cs" | "java" | "kt" | "swift" | "rb" | "php" | "html"
        | "htm" | "css" | "scss" | "sass" | "less" | "vue" | "svelte" | "sql" | "json"
        | "jsonl" | "ndjson" | "yaml" | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf" | "csv"
        | "tsv" | "parquet" | "arrow" | "feather" | "sqlite" | "sqlite3" | "db" | "db3" | "mdf"
        | "ldf" | "ndf" | "m" | "mat" | "mlx" | "slx" | "ipynb" | "r" | "rda" | "rds" | "h5"
        | "hdf5" | "onnx" | "pt" | "pth" | "safetensors" | "gguf" | "bin" => {
            FileCategory::CodeAndData
        }

        // System, Diagnostics, Backups & Temp
        "log" | "tmp" | "temp" | "dmp" | "mdmp" | "hdmp" | "etl" | "evtx" | "pf" | "bak"
        | "old" | "orig" | "cache" | "swp" | "part" | "crdownload" => FileCategory::SystemAndLogs,

        _ => FileCategory::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_windows_extensions_and_system_files_accurately() {
        assert_eq!(classify_file_name("capture.MP4"), FileCategory::Videos);
        assert_eq!(classify_file_name("photo.Heic"), FileCategory::Images);
        assert_eq!(classify_file_name("track.flac"), FileCategory::Audio);
        assert_eq!(classify_file_name("backup.7z"), FileCategory::Archives);
        assert_eq!(
            classify_file_name("Win11_26H2.ISO"),
            FileCategory::DiskAndVmImages
        );
        assert_eq!(
            classify_file_name("wsl_ext4.vhdx"),
            FileCategory::DiskAndVmImages
        );
        assert_eq!(
            classify_file_name("gravity.exe"),
            FileCategory::AppsAndLibraries
        );
        assert_eq!(
            classify_file_name("chunk0.ucas"),
            FileCategory::AppsAndLibraries
        );
        assert_eq!(classify_file_name("spec.PDF"), FileCategory::Documents);
        assert_eq!(classify_file_name("main.rs"), FileCategory::CodeAndData);
        assert_eq!(
            classify_file_name("dataset.parquet"),
            FileCategory::CodeAndData
        );
        assert_eq!(
            classify_file_name("pagefile.sys"),
            FileCategory::SystemAndLogs
        );
        assert_eq!(
            classify_file_name("nvlddmkm.sys"),
            FileCategory::AppsAndLibraries
        );
        assert_eq!(classify_file_name("README"), FileCategory::Other);
        assert_eq!(classify_file_name(".gitignore"), FileCategory::Other);
    }
}
