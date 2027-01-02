//! The installed fonts tried for a script the chosen font lacks: one list per script, used by the
//! interface and by drawings. Each row is a family and the files it is known to be in, in the order
//! they are tried, so a lookup rarely has to read every font on the machine.
//!
//! The search for a character: the known files of its script's list that lie in the font folders;
//! then, in sorted order, the first face in the folders with outlines and the character, read from
//! each file's character map alone and bounded by `MAX_FONT_FILES`. Its answers, "none has it"
//! too, are kept for the process. [`answers`] runs it where it's called, or on a thread of its own.
//! For Han in Chinese text, a face with characters only that Chinese writes goes before an earlier one
//! without them, so a sentence isn't split between a Chinese and a Japanese font.
//!
//! The browser has no font folders. There, the web covers Arabic, Chinese, Japanese and Korean, a
//! font each ([`WebFont`]): a character that lacks a font asks for its script's ([`web_fonts_wanted`]),
//! the text is pending until every font it asked for has come or failed ([`provide_web_font`],
//! [`web_font_failed`]), and it sets whatever they have a glyph for.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::{FaceNames, FaceTable, MAX_FONT_BYTES, face_names, face_tables, font_files, normalize};

/// Installed fonts to try, in order: `(family name, known files)`. A family may come back in a
/// later row, when another font is to be tried before that file.
pub type Candidates = &'static [(&'static str, &'static [&'static str])];

/// The known files of `candidates`, in order.
pub fn candidate_files(candidates: Candidates) -> impl Iterator<Item = &'static str> {
    candidates.iter().flat_map(|(_, files)| files.iter().copied())
}

/// Han and kana, for Japanese text and when no language asks otherwise.
pub const JAPANESE: Candidates = &[
    // Windows
    ("Meiryo", &["C:\\Windows\\Fonts\\meiryo.ttc"]),
    ("Yu Gothic", &["C:\\Windows\\Fonts\\YuGothM.ttc", "C:\\Windows\\Fonts\\YuGothR.ttc"]),
    ("MS Gothic", &["C:\\Windows\\Fonts\\msgothic.ttc"]),
    ("BIZ UDGothic", &["C:\\Windows\\Fonts\\BIZ-UDGothicR.ttc"]),
    ("BIZ UDMincho", &["C:\\Windows\\Fonts\\BIZ-UDMinchoM.ttc"]),
    ("Yu Mincho", &["C:\\Windows\\Fonts\\yumin.ttf"]),
    // macOS
    (
        "Hiragino Sans",
        &[
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/Hiragino Sans W3.ttc",
            "/System/Library/Fonts/Hiragino Sans W4.ttc",
            "/System/Library/Fonts/Hiragino Sans W6.ttc",
            "/System/Library/Fonts/Supplemental/Hiragino Sans W3.ttc",
        ],
    ),
    ("Arial Unicode MS", &["/System/Library/Fonts/Supplemental/Arial Unicode.ttf"]),
    ("Songti SC", &["/System/Library/Fonts/Supplemental/Songti.ttc"]),
    ("PingFang SC", &["/System/Library/Fonts/PingFang.ttc"]),
    ("Hiragino Sans GB", &["/System/Library/Fonts/Hiragino Sans GB.ttc"]),
    ("Apple SD Gothic Neo", &["/System/Library/Fonts/AppleSDGothicNeo.ttc"]),
    ("Arial Unicode MS", &["/Library/Fonts/Arial Unicode.ttf"]),
    ("Hiragino Sans", &["/Library/Fonts/Hiragino Sans W3.ttc"]),
    // Linux
    (
        "Noto Sans CJK JP",
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJKjp-Regular.otf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        ],
    ),
    ("IPAGothic", &["/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf", "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf"]),
    ("TakaoPGothic", &["/usr/share/fonts/truetype/takao-gothic/TakaoPGothic.ttf"]),
    ("TakaoGothic", &["/usr/share/fonts/truetype/takao-gothic/TakaoGothic.ttf"]),
    ("VL PGothic", &["/usr/share/fonts/truetype/vlgothic/VL-PGothic-Regular.ttf"]),
    ("IPAGothic", &["/usr/share/fonts/truetype/ipafont/ipag.ttf"]),
    ("IPAexGothic", &["/usr/share/fonts/truetype/ipaexfont/ipaexg.ttf"]),
    ("IPAGothic", &["/usr/share/fonts/opentype/ipafont/ipag.ttf"]),
    ("IPAexGothic", &["/usr/share/fonts/opentype/ipaexfont/ipaexg.ttf"]),
    ("Droid Sans Fallback", &["/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"]),
    ("AR PL UMing CN", &["/usr/share/fonts/cjkuni-uming/uming.ttc"]),
];

/// Han in traditional Chinese.
pub const TRADITIONAL_CHINESE: Candidates = &[
    // Windows
    ("Microsoft JhengHei", &["C:\\Windows\\Fonts\\msjh.ttc", "C:\\Windows\\Fonts\\msjh.ttf"]),
    // macOS
    ("PingFang TC", &["/System/Library/Fonts/PingFang.ttc"]),
    ("Heiti TC", &["/System/Library/Fonts/STHeiti Light.ttc", "/System/Library/Fonts/STHeiti Medium.ttc"]),
    ("Songti TC", &["/System/Library/Fonts/Supplemental/Songti.ttc"]),
    // Linux
    (
        "Noto Sans CJK TC",
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        ],
    ),
    ("AR PL UMing TW", &["/usr/share/fonts/cjkuni-uming/uming.ttc"]),
];

/// Han in simplified Chinese: many Japanese fonts (Hiragino Gothic, Meiryo, Yu Gothic) lack it.
pub const SIMPLIFIED_CHINESE: Candidates = &[
    // Windows
    ("Microsoft YaHei", &["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\msyh.ttf"]),
    // macOS
    ("PingFang SC", &["/System/Library/Fonts/PingFang.ttc"]),
    ("Hiragino Sans GB", &["/System/Library/Fonts/Hiragino Sans GB.ttc"]),
    ("Heiti SC", &["/System/Library/Fonts/STHeiti Light.ttc", "/System/Library/Fonts/STHeiti Medium.ttc"]),
    ("Songti SC", &["/System/Library/Fonts/Supplemental/Songti.ttc"]),
    ("Arial Unicode MS", &["/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "/Library/Fonts/Arial Unicode.ttf"]),
    // Linux
    (
        "Noto Sans CJK SC",
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        ],
    ),
    ("Droid Sans Fallback", &["/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"]),
];

/// Hangul: a Japanese CJK font (Meiryo, Hiragino) has none. Noto Sans CJK covers it on Linux.
pub const HANGUL: Candidates = &[
    // Windows
    ("Malgun Gothic", &["C:\\Windows\\Fonts\\malgun.ttf"]),
    // macOS
    ("Apple SD Gothic Neo", &["/System/Library/Fonts/AppleSDGothicNeo.ttc"]),
    ("AppleGothic", &["/System/Library/Fonts/Supplemental/AppleGothic.ttf"]),
    // Linux
    ("NanumGothic", &["/usr/share/fonts/truetype/nanum/NanumGothic.ttf", "/usr/share/fonts/nanum/NanumGothic.ttf"]),
    (
        "Noto Sans CJK KR",
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJKkr-Regular.otf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJKkr-Bold.otf",
        ],
    ),
];

/// Thai: without one it shows as empty boxes in the interface (#1902).
pub const THAI: Candidates = &[
    // Windows
    ("Leelawadee UI", &["C:\\Windows\\Fonts\\LeelawUI.ttf"]),
    ("Leelawadee", &["C:\\Windows\\Fonts\\leelawad.ttf"]),
    ("Tahoma", &["C:\\Windows\\Fonts\\tahoma.ttf"]),
    // macOS
    ("Thonburi", &["/System/Library/Fonts/Thonburi.ttc", "/System/Library/Fonts/Supplemental/Thonburi.ttc"]),
    ("Ayuthaya", &["/System/Library/Fonts/Supplemental/Ayuthaya.ttf"]),
    ("Thonburi", &["/Library/Fonts/Thonburi.ttf"]),
    // Linux
    (
        "Noto Sans Thai",
        &[
            "/usr/share/fonts/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansThai[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansThai-Regular.ttf",
        ],
    ),
    ("Loma", &["/usr/share/fonts/truetype/tlwg/Loma.ttf", "/usr/share/fonts/opentype/tlwg/Loma.otf"]),
    ("Garuda", &["/usr/share/fonts/truetype/tlwg/Garuda.ttf", "/usr/share/fonts/opentype/tlwg/Garuda.otf"]),
    ("Loma", &["/usr/share/fonts/tlwg/Loma.otf"]),
];

/// Hebrew: egui's built-in faces have none (#3457).
pub const HEBREW: Candidates = &[
    // Windows
    ("Segoe UI", &["C:\\Windows\\Fonts\\segoeui.ttf"]),
    ("Arial", &["C:\\Windows\\Fonts\\arial.ttf"]),
    // macOS
    ("Arial Hebrew", &["/System/Library/Fonts/ArialHB.ttc"]),
    ("SF Hebrew", &["/System/Library/Fonts/SFHebrew.ttf"]),
    ("Arial", &["/System/Library/Fonts/Supplemental/Arial.ttf"]),
    // Linux
    (
        "Noto Sans Hebrew",
        &[
            "/usr/share/fonts/noto/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/truetype/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/truetype/NotoSansHebrew[wdth,wght].ttf",
            "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansHebrew[wdth,wght].ttf",
            "/usr/share/fonts/google-noto/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansHebrew[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansHebrew[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansHebrew-Regular.ttf",
        ],
    ),
    (
        "DejaVu Sans",
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"],
    ),
];

/// Georgian: Mkhedruli, Asomtavruli and Mtavruli are not in egui's built-in faces. The interface
/// uses a candidate only if it draws Georgian; drawings do not search this list yet.
pub const GEORGIAN: Candidates = &[
    // Windows
    ("Sylfaen", &["C:\\Windows\\Fonts\\sylfaen.ttf"]),
    ("Segoe UI", &["C:\\Windows\\Fonts\\segoeui.ttf"]),
    // macOS
    ("SF Georgian", &["/System/Library/Fonts/SFGeorgian.ttf"]),
    // Linux
    (
        "Noto Sans Georgian",
        &[
            "/usr/share/fonts/noto/NotoSansGeorgian-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansGeorgian-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansGeorgian-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansGeorgian[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansGeorgian-Regular.ttf",
        ],
    ),
    (
        "DejaVu Sans",
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"],
    ),
];

/// Arabic, with the joining forms a shaper uses. egui's built-in faces have none.
pub const ARABIC: Candidates = &[
    // Windows
    ("Segoe UI", &["C:\\Windows\\Fonts\\segoeui.ttf"]),
    ("Tahoma", &["C:\\Windows\\Fonts\\tahoma.ttf"]),
    ("Arial", &["C:\\Windows\\Fonts\\arial.ttf"]),
    // macOS
    ("SF Arabic", &["/System/Library/Fonts/SFArabic.ttf"]),
    ("Geeza Pro", &["/System/Library/Fonts/GeezaPro.ttc", "/System/Library/Fonts/Supplemental/GeezaPro.ttc"]),
    ("Damascus", &["/System/Library/Fonts/Supplemental/Damascus.ttc"]),
    ("Tahoma", &["/System/Library/Fonts/Supplemental/Tahoma.ttf"]),
    // Linux
    (
        "Noto Sans Arabic",
        &[
            "/usr/share/fonts/noto/NotoSansArabic-Regular.ttf",
            "/usr/share/fonts/truetype/NotoSansArabic-Regular.ttf",
            "/usr/share/fonts/truetype/NotoSansArabic[wdth,wght].ttf",
            "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansArabic[wdth,wght].ttf",
            "/usr/share/fonts/google-noto/NotoSansArabic-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansArabic[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansArabic-Regular.ttf",
        ],
    ),
    ("Noto Naskh Arabic", &["/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf", "/usr/share/fonts/noto/NotoNaskhArabic-Regular.ttf"]),
    ("KacstOne", &["/usr/share/fonts/truetype/kacst-one/KacstOne.ttf"]),
    (
        "DejaVu Sans",
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"],
    ),
];

/// Lao: Noto Sans Lao when installed, then system Lao faces (Leelawadee UI on Windows
/// also covers Lao).
pub const LAO: Candidates = &[
    // Windows
    (
        "Noto Sans Lao",
        &[
            "C:\\Windows\\Fonts\\NotoSansLao-Regular.ttf",
            "C:\\Windows\\Fonts\\NotoSansLao[wdth,wght].ttf",
            "C:\\Windows\\Fonts\\NotoSansLao-VariableFont_wdth,wght.ttf",
        ],
    ),
    ("Noto Sans Lao UI", &["C:\\Windows\\Fonts\\NotoSansLaoUI-Regular.ttf"]),
    ("Lao UI", &["C:\\Windows\\Fonts\\LaoUI.ttf"]),
    ("Leelawadee UI", &["C:\\Windows\\Fonts\\LeelawUI.ttf"]),
    ("Leelawadee", &["C:\\Windows\\Fonts\\leelawad.ttf"]),
    // macOS
    ("Noto Sans Lao", &["/Library/Fonts/NotoSansLao-Regular.ttf"]),
    ("Lao Sangam MN", &["/System/Library/Fonts/Supplemental/Lao Sangam MN.ttf", "/System/Library/Fonts/Lao Sangam MN.ttf"]),
    ("Lao MN", &["/System/Library/Fonts/Supplemental/Lao MN.ttc", "/System/Library/Fonts/Lao MN.ttc"]),
    // Linux
    (
        "Noto Sans Lao",
        &[
            "/usr/share/fonts/noto/NotoSansLao-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansLao-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansLao-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansLao[wdth,wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansLao-Regular.ttf",
        ],
    ),
    ("Phetsarath OT", &["/usr/share/fonts/truetype/phetsarath/Phetsarath_OT.ttf", "/usr/share/fonts/opentype/phetsarath/Phetsarath_OT.otf"]),
];

/// Devanagari (Hindi, Marathi, Nepali, Sanskrit, etc.).
pub const DEVANAGARI: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Mangal", &["C:\\Windows\\Fonts\\mangal.ttf"]),
    ("Aparajita", &["C:\\Windows\\Fonts\\aparaj.ttf"]),
    ("Kokila", &["C:\\Windows\\Fonts\\kokila.ttf"]),
    ("Utsaah", &["C:\\Windows\\Fonts\\utsaah.ttf"]),
    (
        "Noto Sans Devanagari",
        &[
            "C:\\Windows\\Fonts\\NotoSansDevanagari-Regular.ttf",
            "C:\\Windows\\Fonts\\NotoSansDevanagari[wdth,wght].ttf",
            "C:\\Windows\\Fonts\\NotoSansDevanagari[wght].ttf",
        ],
    ),
    // macOS
    ("Kohinoor Devanagari", &["/System/Library/Fonts/Supplemental/Kohinoor.ttc", "/System/Library/Fonts/Kohinoor.ttc"]),
    ("Devanagari Sangam MN", &["/System/Library/Fonts/Supplemental/Devanagari Sangam MN.ttc", "/System/Library/Fonts/Devanagari Sangam MN.ttc"]),
    ("Devanagari MT", &["/System/Library/Fonts/Supplemental/DevanagariMT.ttc"]),
    ("ITF Devanagari", &["/System/Library/Fonts/Supplemental/ITFDevanagari.ttc"]),
    ("Noto Sans Devanagari", &["/Library/Fonts/NotoSansDevanagari-Regular.ttf"]),
    // Linux
    (
        "Noto Sans Devanagari",
        &[
            "/usr/share/fonts/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansDevanagari[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansDevanagari[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansDevanagari-Regular.ttf",
        ],
    ),
    (
        "Lohit Devanagari",
        &["/usr/share/fonts/truetype/lohit-devanagari/Lohit-Devanagari.ttf", "/usr/share/fonts/lohit-devanagari/Lohit-Devanagari.ttf"],
    ),
    ("Gargi", &["/usr/share/fonts/truetype/Gargi/Gargi.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Bengali (Bangla, Assamese, etc.).
pub const BENGALI: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Vrinda", &["C:\\Windows\\Fonts\\vrinda.ttf"]),
    ("Shonar Bangla", &["C:\\Windows\\Fonts\\shonar.ttf"]),
    // macOS
    ("Kohinoor Bangla", &["/System/Library/Fonts/Supplemental/KohinoorBangla.ttc"]),
    ("Bangla Sangam MN", &["/System/Library/Fonts/Supplemental/Bangla Sangam MN.ttc"]),
    ("Bangla MN", &["/System/Library/Fonts/Supplemental/Bangla MN.ttc"]),
    // Linux
    (
        "Noto Sans Bengali",
        &[
            "/usr/share/fonts/noto/NotoSansBengali-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansBengali-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansBengali[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansBengali[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansBengali-Regular.ttf",
        ],
    ),
    ("Lohit Bengali", &["/usr/share/fonts/truetype/lohit-beng-bengali/Lohit-Bengali.ttf", "/usr/share/fonts/lohit-bengali/Lohit-Bengali.ttf"]),
    ("Mukti Narrow", &["/usr/share/fonts/truetype/fonts-beng-extra/MuktiNarrow.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Gurmukhi (Punjabi).
pub const GURMUKHI: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Raavi", &["C:\\Windows\\Fonts\\raavi.ttf"]),
    // macOS
    ("Gurmukhi MN", &["/System/Library/Fonts/Supplemental/Gurmukhi MN.ttc"]),
    ("Gurmukhi Sangam MN", &["/System/Library/Fonts/Supplemental/Gurmukhi Sangam MN.ttc"]),
    ("Gurmukhi MT", &["/System/Library/Fonts/Supplemental/Gurmukhi.ttf"]),
    // Linux
    (
        "Noto Sans Gurmukhi",
        &[
            "/usr/share/fonts/noto/NotoSansGurmukhi-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansGurmukhi-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansGurmukhi-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansGurmukhi[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansGurmukhi[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansGurmukhi-Regular.ttf",
        ],
    ),
    ("Lohit Gurmukhi", &["/usr/share/fonts/truetype/lohit-punjabi/Lohit-Gurmukhi.ttf", "/usr/share/fonts/lohit-gurmukhi/Lohit-Gurmukhi.ttf"]),
    ("Saab", &["/usr/share/fonts/truetype/fonts-guru-extra/Saab.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Gujarati.
pub const GUJARATI: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Shruti", &["C:\\Windows\\Fonts\\shruti.ttf"]),
    // macOS
    ("Kohinoor Gujarati", &["/System/Library/Fonts/Supplemental/KohinoorGujarati.ttc"]),
    ("Gujarati Sangam MN", &["/System/Library/Fonts/Supplemental/Gujarati Sangam MN.ttc"]),
    ("Gujarati MT", &["/System/Library/Fonts/Supplemental/GujaratiMT.ttc"]),
    // Linux
    (
        "Noto Sans Gujarati",
        &[
            "/usr/share/fonts/noto/NotoSansGujarati-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansGujarati-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansGujarati-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansGujarati[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansGujarati[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansGujarati-Regular.ttf",
        ],
    ),
    ("Lohit Gujarati", &["/usr/share/fonts/truetype/lohit-gujarati/Lohit-Gujarati.ttf", "/usr/share/fonts/lohit-gujarati/Lohit-Gujarati.ttf"]),
    ("Padmaa", &["/usr/share/fonts/truetype/fonts-gujr-extra/padmaa-Medium-0.5.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Oriya (Odia).
pub const ORIYA: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Kalinga", &["C:\\Windows\\Fonts\\kalinga.ttf"]),
    // macOS
    ("Oriya Sangam MN", &["/System/Library/Fonts/Supplemental/Oriya Sangam MN.ttc"]),
    ("Oriya MN", &["/System/Library/Fonts/Supplemental/Oriya MN.ttc"]),
    // Linux
    (
        "Noto Sans Oriya",
        &[
            "/usr/share/fonts/noto/NotoSansOriya-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansOriya-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansOriya-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansOriya[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansOriya[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansOriya-Regular.ttf",
        ],
    ),
    ("Lohit Odia", &["/usr/share/fonts/truetype/lohit-oriya/Lohit-Odia.ttf", "/usr/share/fonts/lohit-oriya/Lohit-Odia.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Tamil.
pub const TAMIL: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Latha", &["C:\\Windows\\Fonts\\latha.ttf"]),
    ("Vijaya", &["C:\\Windows\\Fonts\\vijaya.ttf"]),
    // macOS
    ("Tamil Sangam MN", &["/System/Library/Fonts/Supplemental/Tamil Sangam MN.ttc"]),
    ("Tamil MN", &["/System/Library/Fonts/Supplemental/Tamil MN.ttc"]),
    ("InaiMathi", &["/System/Library/Fonts/Supplemental/InaiMathi.ttc", "/System/Library/Fonts/Supplemental/InaiMathi-MN.ttc"]),
    // Linux
    (
        "Noto Sans Tamil",
        &[
            "/usr/share/fonts/noto/NotoSansTamil-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansTamil-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansTamil-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansTamil[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansTamil[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansTamil-Regular.ttf",
        ],
    ),
    ("Lohit Tamil", &["/usr/share/fonts/truetype/lohit-tamil/Lohit-Tamil.ttf", "/usr/share/fonts/lohit-tamil/Lohit-Tamil.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Telugu.
pub const TELUGU: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Gautami", &["C:\\Windows\\Fonts\\gautami.ttf"]),
    ("Vani", &["C:\\Windows\\Fonts\\vani.ttf"]),
    // macOS
    ("Kohinoor Telugu", &["/System/Library/Fonts/Supplemental/KohinoorTelugu.ttc"]),
    ("Telugu Sangam MN", &["/System/Library/Fonts/Supplemental/Telugu Sangam MN.ttc"]),
    ("Telugu MN", &["/System/Library/Fonts/Supplemental/Telugu MN.ttc"]),
    // Linux
    (
        "Noto Sans Telugu",
        &[
            "/usr/share/fonts/noto/NotoSansTelugu-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansTelugu-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansTelugu-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansTelugu[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansTelugu[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansTelugu-Regular.ttf",
        ],
    ),
    ("Lohit Telugu", &["/usr/share/fonts/truetype/lohit-telugu/Lohit-Telugu.ttf", "/usr/share/fonts/lohit-telugu/Lohit-Telugu.ttf"]),
    ("Pothana2000", &["/usr/share/fonts/truetype/fonts-telu-extra/Pothana2000.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Kannada.
pub const KANNADA: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Tunga", &["C:\\Windows\\Fonts\\tunga.ttf"]),
    // macOS
    ("Kannada Sangam MN", &["/System/Library/Fonts/Supplemental/Kannada Sangam MN.ttc"]),
    ("Kannada MN", &["/System/Library/Fonts/Supplemental/Kannada MN.ttc"]),
    ("Noto Sans Kannada", &["/System/Library/Fonts/Supplemental/NotoSansKannada.ttc"]),
    // Linux
    (
        "Noto Sans Kannada",
        &[
            "/usr/share/fonts/noto/NotoSansKannada-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansKannada-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansKannada-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansKannada[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansKannada[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansKannada-Regular.ttf",
        ],
    ),
    ("Lohit Kannada", &["/usr/share/fonts/truetype/lohit-kannada/Lohit-Kannada.ttf", "/usr/share/fonts/lohit-kannada/Lohit-Kannada.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Malayalam.
pub const MALAYALAM: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Kartika", &["C:\\Windows\\Fonts\\kartika.ttf"]),
    // macOS
    ("Malayalam Sangam MN", &["/System/Library/Fonts/Supplemental/Malayalam Sangam MN.ttc"]),
    ("Malayalam MN", &["/System/Library/Fonts/Supplemental/Malayalam MN.ttc"]),
    // Linux
    (
        "Noto Sans Malayalam",
        &[
            "/usr/share/fonts/noto/NotoSansMalayalam-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansMalayalam-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansMalayalam-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansMalayalam[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansMalayalam[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansMalayalam-Regular.ttf",
        ],
    ),
    ("Lohit Malayalam", &["/usr/share/fonts/truetype/lohit-malayalam/Lohit-Malayalam.ttf", "/usr/share/fonts/lohit-malayalam/Lohit-Malayalam.ttf"]),
    ("Rachana", &["/usr/share/fonts/truetype/malayalam/Rachana-Regular.ttf"]),
    ("Meera", &["/usr/share/fonts/truetype/malayalam/Meera-Regular.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Sinhala.
pub const SINHALA: Candidates = &[
    // Windows
    ("Nirmala UI", &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf"]),
    ("Iskoola Pota", &["C:\\Windows\\Fonts\\iskpota.ttf"]),
    // macOS
    ("Sinhala Sangam MN", &["/System/Library/Fonts/Supplemental/Sinhala Sangam MN.ttc"]),
    ("Sinhala MN", &["/System/Library/Fonts/Supplemental/Sinhala MN.ttc"]),
    // Linux
    (
        "Noto Sans Sinhala",
        &[
            "/usr/share/fonts/noto/NotoSansSinhala-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansSinhala-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansSinhala-Regular.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansSinhala[wdth,wght].ttf",
            "/usr/share/fonts/google-noto-vf/NotoSansSinhala[wght].ttf",
            "/usr/share/fonts/opentype/noto/NotoSansSinhala-Regular.ttf",
        ],
    ),
    ("LKLUG", &["/usr/share/fonts/truetype/sinhala/lklug.ttf", "/usr/share/fonts/sinhala/lklug.ttf"]),
    ("FreeSans", &["/usr/share/fonts/truetype/freefont/FreeSans.ttf", "/usr/share/fonts/gnu-free/FreeSans.otf"]),
];

/// Largest character map read: a full CJK font's is about a megabyte.
const MAX_CMAP: u32 = 8 << 20;
/// Answers kept; past it the table starts again.
const MAX_ANSWERS: usize = 1 << 16;

/// Whose Han a text wants: its forms differ by language, and no one font has them all.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Han {
    Japanese,
    SimplifiedChinese,
    TraditionalChinese,
    Korean,
}

impl Han {
    /// The drawing's language when it writes Han (a region or script subtag decides Chinese); else
    /// Japanese when the text has kana, Korean when it has Hangul, else simplified Chinese.
    pub fn of(language: &str, text: &str) -> Han {
        let language = language.to_ascii_lowercase();
        let mut tags = language.split(['-', '_']);
        match tags.next() {
            Some("ja") => Han::Japanese,
            Some("ko") => Han::Korean,
            Some("zh") if tags.any(|tag| matches!(tag, "hant" | "tw" | "hk" | "mo")) => Han::TraditionalChinese,
            Some("zh") => Han::SimplifiedChinese,
            _ if text.chars().any(|c| script(c) == Some(Script::Kana)) => Han::Japanese,
            _ if text.chars().any(|c| script(c) == Some(Script::Hangul)) => Han::Korean,
            _ => Han::SimplifiedChinese,
        }
    }

    fn candidates(self) -> Candidates {
        match self {
            Han::Japanese => JAPANESE,
            Han::SimplifiedChinese => SIMPLIFIED_CHINESE,
            Han::TraditionalChinese => TRADITIONAL_CHINESE,
            Han::Korean => HANGUL,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Han::Japanese => "Japanese",
            Han::SimplifiedChinese => "simplified Chinese",
            Han::TraditionalChinese => "traditional Chinese",
            Han::Korean => "Korean",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Script {
    Arabic,
    Hebrew,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Oriya,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Thai,
    Lao,
    Hangul,
    Kana,
    Han,
}

/// The script with a list above that `c` is written in.
fn script(c: char) -> Option<Script> {
    Some(match u32::from(c) {
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => Script::Hebrew,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Script::Arabic,
        0x0900..=0x097F | 0xA8E0..=0xA8FF | 0x11B00..=0x11B5F => Script::Devanagari,
        0x0980..=0x09FF => Script::Bengali,
        0x0A00..=0x0A7F => Script::Gurmukhi,
        0x0A80..=0x0AFF => Script::Gujarati,
        0x0B00..=0x0B7F => Script::Oriya,
        0x0B80..=0x0BFF | 0x11FC0..=0x11FFF => Script::Tamil,
        0x0C00..=0x0C7F => Script::Telugu,
        0x0C80..=0x0CFF => Script::Kannada,
        0x0D00..=0x0D7F => Script::Malayalam,
        0x0D80..=0x0DFF | 0x111E0..=0x111FF => Script::Sinhala,
        0x0E00..=0x0E7F => Script::Thai,
        0x0E80..=0x0EFF => Script::Lao,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Script::Hangul,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Script::Kana,
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF65 | 0x20000..=0x3FFFF => Script::Han,
        _ => return None,
    })
}

/// How a drawing's status names `c`'s script, and the language picked for it when it is Han.
pub(crate) fn script_name(c: char, han: Han) -> (&'static str, Option<&'static str>) {
    match script(c) {
        Some(Script::Arabic) => ("Arabic", None),
        Some(Script::Hebrew) => ("Hebrew", None),
        Some(Script::Devanagari) => ("Devanagari", None),
        Some(Script::Bengali) => ("Bengali", None),
        Some(Script::Gurmukhi) => ("Gurmukhi", None),
        Some(Script::Gujarati) => ("Gujarati", None),
        Some(Script::Oriya) => ("Oriya", None),
        Some(Script::Tamil) => ("Tamil", None),
        Some(Script::Telugu) => ("Telugu", None),
        Some(Script::Kannada) => ("Kannada", None),
        Some(Script::Malayalam) => ("Malayalam", None),
        Some(Script::Sinhala) => ("Sinhala", None),
        Some(Script::Thai) => ("Thai", None),
        Some(Script::Lao) => ("Lao", None),
        Some(Script::Hangul) => ("Hangul", None),
        Some(Script::Kana) => ("Kana", None),
        Some(Script::Han) => ("Han", Some(han.name())),
        None => ("Other text", None),
    }
}

/// One question for the search: which face sets `ch`, in the fonts of `dirs`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Query {
    dirs: Vec<PathBuf>,
    han: Han,
    bold: bool,
    italic: bool,
    ch: char,
}

impl Query {
    pub(crate) fn new(dirs: &[PathBuf], han: Han, bold: bool, italic: bool, ch: char) -> Query {
        Query { dirs: dirs.to_vec(), han, bold, italic, ch }
    }
}

/// A face: its file and its index there.
type Answer = Option<(PathBuf, u32)>;

#[derive(Default)]
struct Search {
    answers: HashMap<Query, Answer>,
    asked: HashSet<Query>,
    running: bool,
    #[cfg(any(test, feature = "test-font-gate"))]
    held: HashSet<char>,
}

impl Search {
    fn answer(&self, query: &Query, _wait: bool) -> Option<&Answer> {
        #[cfg(any(test, feature = "test-font-gate"))]
        if !_wait && self.held.contains(&query.ch) {
            return None;
        }
        self.answers.get(query)
    }
}

fn state() -> std::sync::MutexGuard<'static, Search> {
    static STATE: OnceLock<Mutex<Search>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A font the web app fetches for a script it covers, from its own origin.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WebFont {
    Japanese,
    Korean,
    SimplifiedChinese,
    TraditionalChinese,
    Arabic,
}

/// How a refusal on the web names what it covers.
pub const WEB_COVERS: &str = "the web covers Arabic, Chinese, Japanese and Korean";

/// What stands for a fetched font's file among faces, which are named by their files.
const WEB: &str = "web:";

impl WebFont {
    pub const ALL: [WebFont; 5] = [WebFont::Japanese, WebFont::Korean, WebFont::SimplifiedChinese, WebFont::TraditionalChinese, WebFont::Arabic];

    /// Its file in the web app's `fonts` folder.
    pub fn file(self) -> &'static str {
        match self {
            WebFont::Japanese => "BIZUDPGothic-Regular.ttf",
            WebFont::Korean => "noto-sans-kr/NotoSansKR-Regular.otf",
            WebFont::SimplifiedChinese => "noto-sans-sc/NotoSansSC-Regular.otf",
            WebFont::TraditionalChinese => "noto-sans-tc/NotoSansTC-Regular.otf",
            WebFont::Arabic => "noto-sans-arabic/NotoSansArabic-Regular.ttf",
        }
    }

    /// The font for `ch` on the web: its script's, and for Han, the font of whose Han the text
    /// wants. None for a script the web has no font for.
    fn of(ch: char, han: Han) -> Option<WebFont> {
        Some(match script(ch)? {
            Script::Arabic => WebFont::Arabic,
            Script::Hangul => WebFont::Korean,
            Script::Kana => WebFont::Japanese,
            Script::Han => match han {
                Han::Japanese => WebFont::Japanese,
                Han::SimplifiedChinese => WebFont::SimplifiedChinese,
                Han::TraditionalChinese => WebFont::TraditionalChinese,
                Han::Korean => WebFont::Korean,
            },
            Script::Hebrew
            | Script::Devanagari
            | Script::Bengali
            | Script::Gurmukhi
            | Script::Gujarati
            | Script::Oriya
            | Script::Tamil
            | Script::Telugu
            | Script::Kannada
            | Script::Malayalam
            | Script::Sinhala
            | Script::Thai
            | Script::Lao => return None,
        })
    }

    fn path(self) -> PathBuf {
        PathBuf::from(format!("{WEB}{}", self.file()))
    }
}

/// Where a font the web app fetches stands.
#[derive(Default)]
enum Fetch {
    #[default]
    NotAsked,
    Wanted,
    Here(Arc<Vec<u8>>),
    Failed,
}

/// The fetches, by [`WebFont`] as an index.
fn web_fonts() -> std::sync::MutexGuard<'static, [Fetch; 5]> {
    static FONTS: OnceLock<Mutex<[Fetch; 5]>> = OnceLock::new();
    FONTS.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The fonts a text is waiting for, for the web app to fetch.
pub fn web_fonts_wanted() -> Vec<WebFont> {
    let fonts = web_fonts();
    WebFont::ALL.into_iter().filter(|font| matches!(fonts[*font as usize], Fetch::Wanted)).collect()
}

/// A font the web app fetched: text waiting for it is set on its next try.
pub fn provide_web_font(font: WebFont, bytes: Vec<u8>) {
    web_fonts()[font as usize] = Fetch::Here(Arc::new(bytes));
}

/// A font's fetch failed: what it would set is refused by name.
pub fn web_font_failed(font: WebFont) {
    web_fonts()[font as usize] = Fetch::Failed;
}

/// A fetched font's bytes, when `path` stands for one.
pub(crate) fn web_font_at(path: &Path) -> Option<Arc<Vec<u8>>> {
    let file = path.to_str()?.strip_prefix(WEB)?;
    let font = WebFont::ALL.into_iter().find(|font| font.file() == file)?;
    match &web_fonts()[font as usize] {
        Fetch::Here(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

/// The answers where there are no font folders: each character's web font when it has it. None
/// while a font some character needs isn't here or failed yet: that one is asked for.
fn web_answers(queries: &[Query]) -> Option<Vec<Answer>> {
    let mut fonts = web_fonts();
    let mut waiting = false;
    for font in queries.iter().filter_map(|query| WebFont::of(query.ch, query.han)) {
        let fetch = &mut fonts[font as usize];
        if matches!(fetch, Fetch::NotAsked | Fetch::Wanted) {
            *fetch = Fetch::Wanted;
            waiting = true;
        }
    }
    if waiting {
        return None;
    }
    // Each font's face read once, for all its characters.
    let mut faces = HashMap::new();
    let answers = queries.iter().map(|query| {
        let font = WebFont::of(query.ch, query.han)?;
        let Fetch::Here(bytes) = &fonts[font as usize] else { return None };
        let face = faces.entry(font).or_insert_with(|| ttf_parser::Face::parse(bytes, 0).ok());
        let has = face.as_ref().is_some_and(|face| face.glyph_index(query.ch).is_some_and(|glyph| glyph.0 != 0));
        has.then(|| (font.path(), 0))
    });
    Some(answers.collect())
}

/// The answer the search has given to `query`, without searching.
pub(crate) fn answered(query: &Query) -> Answer {
    if query.dirs.is_empty() {
        // Asks for nothing: only a font already here answers. The lock ends with the check, as
        // `web_answers` takes it again.
        let here = WebFont::of(query.ch, query.han).is_some_and(|font| matches!(web_fonts()[font as usize], Fetch::Here(_)));
        if !here {
            return None;
        }
        return web_answers(std::slice::from_ref(query)).into_iter().flatten().next().flatten();
    }
    state().answer(query, false).cloned().flatten()
}

/// The answers to `queries`, in order. With `wait` the search runs here; else the ones not known
/// yet go to a thread, and this is None until they are in (a system with no threads waits).
pub(crate) fn answers(queries: &[Query], wait: bool) -> Option<Vec<Answer>> {
    answers_with_worker(queries, wait, || std::thread::Builder::new().name("font-search".into()).spawn(run_asked).map(drop))
}

pub(crate) fn answers_with_worker(queries: &[Query], wait: bool, start_worker: impl FnOnce() -> std::io::Result<()>) -> Option<Vec<Answer>> {
    if queries.iter().all(|query| query.dirs.is_empty()) {
        return web_answers(queries);
    }
    let unknown: Vec<Query> = {
        let mut search = state();
        let unknown: Vec<Query> = queries.iter().filter(|query| !search.answers.contains_key(*query)).cloned().collect();
        if !wait && !unknown.is_empty() {
            search.asked.extend(unknown);
            if !search.running {
                search.running = true;
                drop(search);
                if start_worker().is_err() {
                    run_asked();
                    return known(queries, false);
                }
            }
            return None;
        }
        unknown
    };
    if !unknown.is_empty() {
        store(search(&unknown));
    }
    known(queries, wait)
}

fn known(queries: &[Query], wait: bool) -> Option<Vec<Answer>> {
    let search = state();
    queries.iter().map(|query| search.answer(query, wait).cloned()).collect()
}

fn store(found: Vec<(Query, Answer)>) {
    store_in(&mut state(), found);
}

/// [`store`] under a lock already held.
fn store_in(search: &mut Search, found: Vec<(Query, Answer)>) {
    if search.answers.len() + found.len() > MAX_ANSWERS {
        search.answers.clear();
    }
    search.answers.extend(found);
}

/// The search thread's mark while it runs, with the queries it is searching for. The thread clears
/// the mark itself when nothing is left to ask. Dropped before that, as when a search stops part-way
/// (a panic), it clears the mark too, and what it held is answered as a miss: text waiting for it is
/// set as text no font has, instead of waiting for the rest of the session. What was asked meanwhile
/// was never searched, so it stays asked, and the next request for it starts a search.
pub(crate) struct Running {
    pub(crate) held: Vec<Query>,
    done: bool,
}

impl Running {
    pub(crate) fn start() -> Running {
        state().running = true;
        Running { held: Vec::new(), done: false }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        // Under one lock, so no request sees the mark cleared before the held queries are answered
        // and starts a search for them again.
        let mut search = state();
        search.running = false;
        store_in(&mut search, self.held.drain(..).map(|query| (query, None)).collect());
    }
}

/// The thread's work: what has been asked, until nothing is left.
fn run_asked() {
    let mut running = Running::start();
    loop {
        {
            let mut search = state();
            if search.asked.is_empty() {
                // Cleared under the same lock as the look, so a query asked just after starts a thread.
                search.running = false;
                running.done = true;
                return;
            }
            running.held = search.asked.drain().collect();
        }
        let found = search(&running.held);
        // Admitted here, so the window doesn't read and hash them when it asks again.
        for (path, index) in found.iter().filter_map(|(_, answer)| answer.as_ref()) {
            crate::paper_text::warm(path, *index);
        }
        store(found);
        running.held.clear();
    }
}

fn search(queries: &[Query]) -> Vec<(Query, Answer)> {
    let mut out = Vec::with_capacity(queries.len());
    let mut rest: HashMap<&[PathBuf], Vec<&Query>> = HashMap::new();
    for query in queries {
        match known_face(query) {
            Some(face) => out.push((query.clone(), Some(face))),
            None => rest.entry(query.dirs.as_slice()).or_default().push(query),
        }
    }
    for (dirs, left) in rest {
        out.extend(last_resort(dirs, left));
    }
    out
}

/// `candidates` for a character: its script's list.
fn candidates(ch: char, han: Han) -> Candidates {
    match script(ch) {
        Some(Script::Arabic) => ARABIC,
        Some(Script::Hebrew) => HEBREW,
        Some(Script::Devanagari) => DEVANAGARI,
        Some(Script::Bengali) => BENGALI,
        Some(Script::Gurmukhi) => GURMUKHI,
        Some(Script::Gujarati) => GUJARATI,
        Some(Script::Oriya) => ORIYA,
        Some(Script::Tamil) => TAMIL,
        Some(Script::Telugu) => TELUGU,
        Some(Script::Kannada) => KANNADA,
        Some(Script::Malayalam) => MALAYALAM,
        Some(Script::Sinhala) => SINHALA,
        Some(Script::Thai) => THAI,
        Some(Script::Lao) => LAO,
        Some(Script::Hangul) => HANGUL,
        Some(Script::Kana) => JAPANESE,
        Some(Script::Han) => han.candidates(),
        None => &[],
    }
}

/// How near a face's style is to the one asked for, up to [`IN_STYLE`]: bold counts before italic.
fn style_rank(face: &FaceNames, query: &Query) -> u32 {
    2 * u32::from(face.bold == query.bold) + u32::from(face.italic == query.italic)
}

/// The [`style_rank`] of a face in the style asked for.
const IN_STYLE: u32 = 3;

/// The first of the list's families with a known file, lying in the query's folders, with the
/// character: of the family's files, the face nearest the style asked for, the first of equals.
fn known_face(query: &Query) -> Option<(PathBuf, u32)> {
    for (family, files) in candidates(query.ch, query.han) {
        let want = normalize(family);
        let mut best: Option<(u32, (PathBuf, u32))> = None;
        for path in files.iter().filter_map(|file| located(&query.dirs, file)) {
            let faces = face_names(&path);
            let Some(face) = faces.iter().rev().max_by_key(|face| face.score(&want, query.bold, query.italic)) else { continue };
            let rank = style_rank(face, query);
            if best.as_ref().is_some_and(|(found, _)| *found >= rank) {
                continue;
            }
            let tables = face_tables(&path, b"cmap", MAX_CMAP);
            if tables.iter().any(|table| table.index == face.index && sets(table, query.ch)) {
                best = Some((rank, (path, face.index)));
                if rank == IN_STYLE {
                    break;
                }
            }
        }
        if let Some((_, found)) = best {
            return Some(found);
        }
    }
    None
}

/// A known file under one of `dirs`: at its own path, or by its name directly in a folder.
fn located(dirs: &[PathBuf], file: &str) -> Option<PathBuf> {
    let known = Path::new(file);
    if dirs.iter().any(|dir| known.starts_with(dir)) && known.is_file() {
        return Some(known.to_path_buf());
    }
    let name = file.rsplit(['/', '\\']).next()?;
    dirs.iter().map(|dir| dir.join(name)).find(|path| path.is_file())
}

/// The first face in the folders, in sorted order, with outlines and each query's character; one in
/// the style asked for goes before an earlier one in another (`Sans-Bold.ttf` sorts before
/// `Sans.ttf`), and when there is none the nearest in style answers. Before style goes the
/// [`language_rank`].
fn last_resort(dirs: &[PathBuf], left: Vec<&Query>) -> Vec<(Query, Answer)> {
    let mut out = Vec::with_capacity(left.len());
    let mut left: Vec<(&Query, Option<((u32, u32), (PathBuf, u32))>)> = left.into_iter().map(|query| (query, None)).collect();
    for path in font_files(dirs) {
        if left.is_empty() {
            break;
        }
        if placeholder(&path) || std::fs::metadata(&path).map_or(true, |meta| meta.len() > MAX_FONT_BYTES) {
            continue;
        }
        for face in face_tables(&path, b"cmap", MAX_CMAP) {
            left.retain_mut(|(query, other)| {
                if !sets(&face, query.ch) {
                    return true;
                }
                let style = face_names(&path).iter().find(|names| names.index == face.index).map_or(0, |names| style_rank(names, query));
                let rank = (language_rank(&path, &face, query), style);
                if rank == (IN_LANGUAGE, IN_STYLE) {
                    out.push(((*query).clone(), Some((path.clone(), face.index))));
                    return false;
                }
                if other.as_ref().is_none_or(|(found, _)| rank > *found) {
                    *other = Some((rank, (path.clone(), face.index)));
                }
                true
            });
        }
    }
    out.extend(left.into_iter().map(|(query, other)| (query.clone(), other.map(|(_, face)| face))));
    out
}

/// The best [`language_rank`].
const IN_LANGUAGE: u32 = 2;

/// How well a face suits the language of a Han character, up to [`IN_LANGUAGE`]. Japanese fonts
/// have many of the characters of a Chinese sentence but not all, so for Chinese a face with
/// characters that only its Chinese writes goes first, and GNU Unifont, a bitmap-style font with
/// nearly every character, goes last. The same face then answers for each character of a text.
/// Every face suits other text alike.
fn language_rank(path: &Path, face: &FaceTable, query: &Query) -> u32 {
    let probes = match query.han {
        Han::SimplifiedChinese => "说这线边",
        Han::TraditionalChinese => "說啟",
        Han::Japanese | Han::Korean => return IN_LANGUAGE,
    };
    // Ideographs and a sentence's punctuation. Other signs of these blocks (〒) stay with the
    // symbols beside them.
    let in_a_sentence = matches!(
        u32::from(query.ch),
        0x2E80..=0x2FDF | 0x3001..=0x3002 | 0x3008..=0x3011 | 0x3014..=0x301B | 0x301D..=0x301F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF01..=0xFF65 | 0x20000..=0x3FFFF
    );
    if !in_a_sentence {
        return IN_LANGUAGE;
    }
    if path.file_stem().is_some_and(|stem| normalize(&stem.to_string_lossy()).contains("unifont")) {
        0
    } else if probes.chars().all(|ch| sets(face, ch)) {
        IN_LANGUAGE
    } else {
        1
    }
}

/// A font whose glyphs stand in for characters rather than set them: the Last Resort font
/// (macOS's `/System/Library/Fonts/LastResort.otf`, Unicode's `LastResort-Regular.ttf` and
/// `LastResortHE-Regular.ttf`) maps every code point, unassigned ones too, to a box naming its
/// block. Text "set" in it would be boxes, so it is never a fallback.
pub(super) fn placeholder(path: &Path) -> bool {
    path.file_stem().is_some_and(|stem| normalize(&stem.to_string_lossy()).contains("lastresort"))
}

/// Whether a face has outlines and a glyph for `ch`, by its character map.
fn sets(face: &FaceTable, ch: char) -> bool {
    let Some(cmap) = face.table.as_deref().filter(|_| face.outlines).and_then(ttf_parser::cmap::Table::parse) else { return false };
    cmap.subtables.into_iter().filter(|table| table.is_unicode()).any(|table| table.glyph_index(u32::from(ch)).is_some_and(|glyph| glyph.0 != 0))
}

/// A held character stays pending for nonblocking reads even if its answer is already cached.
/// The search can finish on the caller's thread when the OS cannot start a worker.
#[cfg(any(test, feature = "test-font-gate"))]
pub mod gate {
    use super::state;

    /// Holds back the answer for `ch` until the returned hold is dropped.
    pub fn hold(ch: char) -> Hold {
        state().held.insert(ch);
        Hold(ch)
    }

    pub struct Hold(char);

    impl Drop for Hold {
        fn drop(&mut self) {
            state().held.remove(&self.0);
        }
    }
}
