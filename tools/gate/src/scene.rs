//! What a program starts with: its settings, its window, its environment.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;

use crate::program::{own_exe, to_front, Kind, Program};

/// What is inside of the frame, in pixels of the screen, and where.
pub const SIZE: (i32, i32) = (1600, 1000);
const CORNER: (i32, i32) = (150, 60);

pub struct Place {
    pub world: PathBuf,
    pub out: PathBuf,
    pub web: PathBuf,
    pub native: PathBuf,
    /// The native program with marks, for the work of each frame.
    pub marks: PathBuf,
}

impl Place {
    pub fn repo(&self, name: &str) -> PathBuf {
        if name == "shop" {
            self.world.join("small").join("shop")
        } else {
            self.world.join(name)
        }
    }

    /// A copy of the small repository for one program alone. Where both are open
    /// at once, each would otherwise see what the Git of the other one writes,
    /// read everything again, and so keep the other one busy.
    pub fn own_shop(&self, kind: Kind) -> Result<String, String> {
        let name = format!("runs/{}-own", kind.name());
        let folder = self.world.join(&name);
        if !folder.exists() {
            for part in ["shop", "origin.git"] {
                copy(&self.world.join("small").join(part), &folder.join(part))
                    .map_err(|e| format!("copying: {e}"))?;
            }
        }
        Ok(name + "/shop")
    }

    pub fn folder(&self, kind: Kind, scene: &str) -> PathBuf {
        self.world.join("runs").join(format!("{}-{scene}", kind.name()))
    }
}

pub fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let there = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &there)?
        } else {
            std::fs::copy(entry.path(), there).map(drop)?
        }
    }
    Ok(())
}

/// How a program is started. Every start of a scene begins with the same
/// settings, and WebView2 keeps its folder, so that it is a warm one.
pub struct Scene<'a> {
    pub place: &'a Place,
    pub kind: Kind,
    pub name: &'a str,
    /// The last one is in front.
    pub repos: &'a [&'a str],
    pub marks: bool,
    pub vars: Vec<(&'static str, String)>,
    /// More of `settings.toml`: whole tables.
    pub settings: &'a str,
}

impl Scene<'_> {
    pub fn folder(&self) -> PathBuf {
        self.place.folder(self.kind, self.name)
    }

    /// Where the shell of the terminal writes what it knows.
    pub fn shell(&self) -> PathBuf {
        self.folder().join("shell")
    }

    fn write_settings(&self) -> std::io::Result<()> {
        let (config, shell) = (self.folder().join("config"), self.shell());
        std::fs::create_dir_all(&config)?;
        std::fs::create_dir_all(&shell)?;
        for file in ["typed", "shell", "flood"] {
            let _ = std::fs::remove_file(shell.join(file));
        }
        // Only what this start has to tell.
        let _ = std::fs::remove_file(config.join("logs").join("problems.log"));
        let path = |name: &str| self.place.repo(name).display().to_string().replace('/', "\\");
        // Pictures of authors would come from gravatar.com, which is told who
        // they are, and would make the numbers depend on the network.
        let mut text = format!(
            "[ui]\nlocale = \"en\"\nterminal_shell = '{}'\n\n[ui.display]\ngraph_avatars = false\n\n\
             [session]\nactive = '{}'\n",
            own_exe().display(),
            path(self.repos.last().unwrap_or(&"shop"))
        );
        for repo in self.repos {
            text += &format!("\n[[session.tabs]]\npath = '{}'\n", path(repo));
        }
        text += self.settings;
        std::fs::write(config.join("settings.toml"), text)?;
        // Chosen, so that the web interface does not offer the other one.
        std::fs::write(config.join("interface.json"), r#"{"interface":"web"}"#)?;
        let mut frame = RECT { left: 0, top: 0, right: SIZE.0, bottom: SIZE.1 };
        unsafe {
            let _ = AdjustWindowRectExForDpi(
                &mut frame,
                WS_OVERLAPPEDWINDOW,
                false,
                Default::default(),
                GetDpiForSystem(),
            );
        }
        let window = json!({ "left": CORNER.0 + frame.left, "top": CORNER.1 + frame.top,
            "right": CORNER.0 + frame.right, "bottom": CORNER.1 + frame.bottom, "maximized": false });
        std::fs::write(config.join("window.json"), window.to_string())?;
        std::fs::write(
            config.join("ui-state.json"),
            json!({ "version": 1, "imported": true, "values": {} }).to_string(),
        )
    }

    /// Starts it without waiting for anything.
    pub fn start(&self) -> Result<Program, String> {
        self.write_settings().map_err(|e| format!("settings: {e}"))?;
        let folder = self.folder();
        let mut vars = vec![
            ("GUD_CONFIG_DIR", folder.join("config").display().to_string()),
            ("GATE_SHELL", self.shell().display().to_string()),
            ("GIT_CONFIG_GLOBAL", self.place.world.join("gitconfig").display().to_string()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            // Nothing here may reach the network.
            ("HTTP_PROXY", "http://127.0.0.1:9".into()),
            ("HTTPS_PROXY", "http://127.0.0.1:9".into()),
        ];
        // Each program itself, also when the other one is beside it.
        vars.push(("GUD_INTERFACE", if self.kind == Kind::Web { "web" } else { "native" }.into()));
        if self.kind == Kind::Web {
            let data = self.place.world.join("runs").join(format!("webview2-{}", self.name));
            vars.push(("WEBVIEW2_USER_DATA_FOLDER", data.display().to_string()));
        }
        vars.extend(self.vars.iter().map(|(name, value)| (*name, value.clone())));
        let exe = match self.kind {
            Kind::Web => &self.place.web,
            Kind::Native if self.marks => &self.place.marks,
            Kind::Native => &self.place.native,
        };
        Program::start(self.kind, exe, &folder, &vars)
    }

    /// Starts it and waits until its window is there, in front and of the right size.
    pub fn open(&self) -> Result<Program, String> {
        let mut program = self.start()?;
        program.find_window()?;
        settle(&program)?;
        Ok(program)
    }
}

pub fn settle(program: &Program) -> Result<(), String> {
    for _ in 0..100 {
        let client = program.client();
        if (client.right - client.left, client.bottom - client.top) == SIZE {
            program.keep_on_top();
            if to_front(program.window) {
                return Ok(());
            }
            return Err(format!("{} does not come to the front", program.kind.name()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!("the window of {} is {:?} instead of {SIZE:?}", program.kind.name(), program.client()))
}

/// Part of the window, given in pixels inside of the frame, on the screen.
pub fn on_screen(program: &Program, [left, top, right, bottom]: [i32; 4]) -> RECT {
    let client = program.client();
    RECT {
        left: client.left + left,
        top: client.top + top,
        right: client.left + right,
        bottom: client.top + bottom,
    }
}

/// Where that will be before there is a window.
pub fn expected([left, top, right, bottom]: [i32; 4]) -> RECT {
    RECT { left: CORNER.0 + left, top: CORNER.1 + top, right: CORNER.0 + right, bottom: CORNER.1 + bottom }
}

pub fn save(file: &Path, width: u32, height: u32, bgra: &[u8]) -> Result<(), String> {
    let mut rgb = Vec::with_capacity(bgra.len() / 4 * 3);
    for pixel in bgra.as_chunks::<4>().0 {
        rgb.extend([pixel[2], pixel[1], pixel[0]]);
    }
    let out = std::fs::File::create(file).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&rgb)).map_err(|e| e.to_string())
}

/// What the whole window shows on the screen, as a file.
pub fn picture(program: &Program, file: &Path) -> Result<(), String> {
    let area = on_screen(program, [0, 0, SIZE.0, SIZE.1]);
    let (width, height, pixels) = grab(area)?;
    save(file, width, height, &pixels)
}

pub fn grab(area: RECT) -> Result<(u32, u32, Vec<u8>), String> {
    use windows::Win32::Graphics::Gdi::*;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    unsafe {
        let screen = GetDC(None);
        let target = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let before = SelectObject(target, bitmap.into());
        let copied = BitBlt(target, 0, 0, width, height, Some(screen), area.left, area.top, SRCCOPY);
        SelectObject(target, before);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        GetDIBits(
            target,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(target);
        ReleaseDC(None, screen);
        copied.map_err(|e| e.to_string())?;
        Ok((width as u32, height as u32, pixels))
    }
}
