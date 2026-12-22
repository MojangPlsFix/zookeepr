//! M5.B5 icon asset checks (AC-TRAY-11, AC-TRAY-26): the shipped files under `assets/icons/` against
//! `metrics.logo` in `docs/ui/ui-spec.toml`.

#![allow(clippy::needless_range_loop)] // grid cells are addressed by (x, y)

use std::path::{Path, PathBuf};

use super::parse_grid;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn logo() -> toml::Table {
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(repo().join("docs/ui/ui-spec.toml")).expect("ui-spec")).expect("toml");
    spec["metrics"]["logo"].as_table().expect("metrics.logo").clone()
}

fn sizes(logo: &toml::Table, key: &str) -> Vec<u32> {
    logo[key]
        .as_array()
        .unwrap_or_else(|| panic!("metrics.logo.{key}"))
        .iter()
        .map(|v| u32::try_from(v.as_integer().expect("size")).expect("size fits"))
        .collect()
}

fn icon(rel: &str) -> PathBuf {
    repo().join("assets/icons").join(rel)
}

fn decode(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("PNG")
        .to_rgba8()
}

fn read_png(rel: &str) -> image::RgbaImage {
    decode(&std::fs::read(icon(rel)).unwrap_or_else(|e| panic!("{rel}: {e}")))
}

/// The ICO's directory: (size, PNG payload) per entry.
fn ico_entries(bytes: &[u8]) -> Vec<(u32, Vec<u8>)> {
    assert_eq!(&bytes[..4], [0, 0, 1, 0], "ICO header");
    let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    (0..count)
        .map(|i| {
            let e = &bytes[6 + 16 * i..22 + 16 * i];
            let size = if e[0] == 0 { 256 } else { u32::from(e[0]) };
            let len = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
            let at = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
            (size, bytes[at..at + len].to_vec())
        })
        .collect()
}

fn grid_of(logo: &toml::Table, key: &str) -> super::Grid {
    let svg = std::fs::read_to_string(repo().join(logo[key].as_str().expect(key))).expect("svg");
    parse_grid(&svg).expect("16 px grid")
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// A 16 px app-icon raster is the hand-drawn "On the terminal" grid: white cells on a black tile (the corner pixels
/// transparent unless the mark uses them).
fn assert_mark_16(img: &image::RgbaImage, mark: &super::Grid, what: &str) {
    assert_eq!(img.dimensions(), (16, 16), "{what}");
    for y in 0..16usize {
        for x in 0..16usize {
            let corner = matches!(x, 0 | 15) && matches!(y, 0 | 15);
            let want = if mark[y][x] {
                WHITE
            } else if corner {
                [0, 0, 0, 0]
            } else {
                BLACK
            };
            assert_eq!(img.get_pixel(x as u32, y as u32).0, want, "{what}: pixel {x},{y}");
        }
    }
}

/// AC-TRAY-11: the ICO holds every `metrics.logo.ico_sizes` size and the hicolor PNGs exist at
/// `metrics.logo.hicolor_sizes`, each really that size.
#[test]
fn ac_tray_11_ico_and_hicolor_sizes() {
    let logo = logo();
    let mut want = sizes(&logo, "ico_sizes");
    want.sort_unstable();
    let bytes = std::fs::read(icon("zookeepr.ico")).expect("zookeepr.ico");
    let entries = ico_entries(&bytes);
    let mut got: Vec<u32> = entries.iter().map(|(s, _)| *s).collect();
    got.sort_unstable();
    assert_eq!(got, want, "ICO sizes");
    for (size, data) in &entries {
        assert_eq!(decode(data).dimensions(), (*size, *size), "ICO entry {size}");
    }
    for size in sizes(&logo, "hicolor_sizes") {
        let img = read_png(&format!("hicolor/{size}x{size}/apps/zookeepr.png"));
        assert_eq!(img.dimensions(), (size, size), "hicolor {size}");
    }
    assert!(icon("hicolor/scalable/apps/zookeepr.svg").is_file());
}

/// AC-TRAY-27: the test builds' icon is the app icon inverted, at the same sizes: a white tile, a black mark.
#[test]
fn ac_tray_27_the_dev_app_icon_is_the_app_icon_inverted() {
    let entries = |name: &str| ico_entries(&std::fs::read(icon(name)).unwrap_or_else(|e| panic!("{name}: {e}")));
    let (app, dev) = (entries("zookeepr.ico"), entries("zookeepr-dev.ico"));
    assert_eq!(app.len(), dev.len());
    for ((size, app), (dev_size, dev)) in app.iter().zip(&dev) {
        assert_eq!(size, dev_size);
        for (a, d) in decode(app).pixels().zip(decode(dev).pixels()) {
            assert_eq!(d.0, [255 - a.0[0], 255 - a.0[1], 255 - a.0[2], a.0[3]], "{size} px");
        }
    }
}

/// AC-TRAY-26: the app icon (ICO, hicolor, scalable, README image) comes from "On the terminal", the tray rasters
/// and the toast PNG from "Huddle", the 16 px sizes from the hand-drawn grids, and the Windows zip's `icons\` is
/// exactly `metrics.logo.windows_zip_icons`.
#[test]
fn ac_tray_26_assets_come_from_the_right_mark() {
    let logo = logo();
    let mark = grid_of(&logo, "mark_16");
    let huddle = grid_of(&logo, "tray_16");
    assert_ne!(mark, huddle, "the two marks differ");

    // App icon, 16 px: the ICO entry and the hicolor PNG are the hand-drawn mark.
    let bytes = std::fs::read(icon("zookeepr.ico")).expect("ico");
    let ico16 = ico_entries(&bytes)
        .into_iter()
        .find(|(s, _)| *s == 16)
        .expect("16 px entry")
        .1;
    assert_mark_16(&decode(&ico16), &mark, "ICO 16");
    assert_mark_16(&read_png("hicolor/16x16/apps/zookeepr.png"), &mark, "hicolor 16");

    // Larger app icons: a white pixel inside the terminal bar (a cell the Huddle never fills), a transparent corner.
    let big = read_png("hicolor/256x256/apps/zookeepr.png");
    assert_eq!(big.get_pixel(190, 190).0, WHITE, "terminal bar of On the terminal");
    assert_eq!(big.get_pixel(0, 0).0[3], 0, "tile corner is transparent");
    assert_eq!(big.get_pixel(128, 4).0, BLACK, "tile");

    // The scalable icon and the README image are the same mark.
    let mark_svg = std::fs::read_to_string(repo().join(logo["mark"].as_str().unwrap())).expect("mark svg");
    let tray_svg = std::fs::read_to_string(repo().join(logo["tray"].as_str().unwrap())).expect("tray svg");
    let scalable = std::fs::read_to_string(icon("hicolor/scalable/apps/zookeepr.svg")).expect("svg");
    let first_group = &mark_svg[mark_svg.find("<g mask=").expect("mask group")..];
    let first_group = &first_group[..first_group.find("</g>").unwrap()];
    assert!(
        scalable.contains(&first_group.replace("stroke=\"#000\"", "stroke=\"#fff\"")),
        "the mark's paths"
    );
    assert!(!scalable.contains("id=\"h0\""), "no Huddle mask in the app icon");
    assert!(tray_svg.contains("id=\"h0\""));
    let readme = read_png("zookeepr-readme.png");
    assert_eq!(
        readme.get_pixel(480 * 190 / 256, 480 * 190 / 256).0,
        WHITE,
        "README terminal bar"
    );

    // Tray rasters: one strip per variant, `tray_sizes` left to right; the 16 px slice is the Huddle grid in the
    // variant's colour with only alpha 0 or 255.
    let tray = sizes(&logo, "tray_sizes");
    let width: u32 = tray.iter().sum();
    for (file, rgb) in [("tray-dark.png", [255u8, 255, 255]), ("tray-light.png", [0, 0, 0])] {
        let img = read_png(file);
        assert_eq!(img.dimensions(), (width, *tray.iter().max().unwrap()), "{file}");
        for y in 0..16usize {
            for x in 0..16usize {
                let want = if huddle[y][x] {
                    [rgb[0], rgb[1], rgb[2], 255]
                } else {
                    [0, 0, 0, 0]
                };
                let got = img.get_pixel(x as u32, y as u32).0;
                assert_eq!(
                    got,
                    if huddle[y][x] {
                        want
                    } else {
                        [got[0], got[1], got[2], 0]
                    },
                    "{file} {x},{y}"
                );
            }
        }
        // The larger slices are the vector Huddle in the same colour: every visible pixel has the variant's RGB.
        let mut left = tray[0];
        for &size in &tray[1..] {
            let mut lit = 0;
            for y in 0..size {
                for x in left..left + size {
                    let p = img.get_pixel(x, y).0;
                    if p[3] > 0 {
                        lit += 1;
                        assert_eq!(&p[..3], &rgb, "{file} {size} px slice");
                    }
                }
            }
            assert!(lit > size, "{file}: the {size} px raster is not empty");
            left += size;
        }
    }

    // Toast: the Huddle grid at 10x with a 48 px margin, white on the black tile.
    let toast = read_png("zookeepr-toast.png");
    assert_eq!(toast.dimensions(), (256, 256));
    for y in 0..16usize {
        for x in 0..16usize {
            let (px, py) = (48 + x as u32 * 10 + 5, 48 + y as u32 * 10 + 5);
            let want = if huddle[y][x] { WHITE } else { BLACK };
            assert_eq!(toast.get_pixel(px, py).0, want, "toast cell {x},{y}");
        }
    }
    assert_eq!(toast.get_pixel(0, 0).0[3], 0, "tile corner is transparent");

    // Every file the Windows zip's `icons\` ships exists. That the release manifest (`ci/dist-manifest.py`) lists
    // exactly these is `just icons-check` (`zip_icons_match_spec`): a view-model test runs no programs (D37 audit).
    let spec: Vec<&str> = logo["windows_zip_icons"]
        .as_array()
        .expect("windows_zip_icons")
        .iter()
        .map(|v| v.as_str().expect("name"))
        .collect();
    assert!(!spec.is_empty(), "metrics.logo.windows_zip_icons");
    for name in spec {
        assert!(icon(name).is_file(), "assets/icons/{name} is what the zip ships");
    }
}
