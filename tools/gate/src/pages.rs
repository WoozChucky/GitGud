//! Opens every page once, closes it, and looks what of it stays in memory. In a
//! small repository, with a host, a Jira and an AI on this computer that `run.ps1`
//! starts: the ones of tools/native-shots.

use serde_json::{json, Value};

use crate::parts::{git, sleep, Done, Gate};
use crate::program::{Kind, Program};
use crate::scene::{copy, Place};

/// Where `run.ps1` lets the host listen.
const HOST: &str = "http://127.0.0.1:9445";

/// What a user does to get to a page. The places are the same in both programs
/// unless there are two; `gate try` shows them.
enum Act {
    Click(i32, i32),
    Right(i32, i32),
    /// In web and in native.
    Each((i32, i32), (i32, i32)),
    Escape,
    Wait(u64),
}
use Act::{Click, Each, Escape, Right, Wait};

const PAGES: &[(&str, &[Act])] = &[
    ("menu", &[Right(162, 337)]),
    ("pull-new", &[Click(260, 549), Wait(2000)]),
    // The branches, remotes and stashes leave their room to the lists.
    ("pulls", &[Escape, Click(141, 125), Click(141, 163), Click(141, 202), Click(158, 318), Wait(1500)]),
    ("pull", &[Click(162, 450), Wait(1500)]),
    ("issues", &[Click(162, 450), Click(158, 318), Click(158, 356), Wait(1500)]),
    ("issue", &[Click(162, 490), Wait(1000)]),
    ("jira", &[Escape, Click(158, 356), Click(158, 394), Wait(1500)]),
    ("ticket", &[Click(162, 616), Wait(1000)]),
    ("focus", &[Click(162, 616), Click(158, 394), Click(1465, 24), Wait(1500)]),
    ("commit", &[Click(451, 25), Click(760, 193), Wait(800)]),
    ("explain", &[Click(1503, 77), Wait(1500)]),
    ("file", &[Escape, Click(1155, 331), Wait(800)]),
    ("file-split", &[Click(858, 130), Wait(500)]),
    ("file-whole", &[Click(969, 130), Wait(500)]),
    ("file-blame", &[Click(1024, 130), Wait(1000)]),
    ("changes", &[Click(361, 130), Click(760, 158), Wait(500)]),
    ("changes-file", &[Click(1354, 192), Wait(800)]),
    ("written", &[Click(361, 130), Click(1515, 701), Wait(1500)]),
    ("reflog", &[Click(1037, 77), Click(1140, 274), Wait(700)]),
    ("terminal", &[Escape, Click(992, 77), Wait(2500)]),
    ("bell", &[Click(1045, 663), Click(1532, 24)]),
    ("shortcuts", &[Escape, Click(1477, 984)]),
    ("about", &[Escape, Click(1558, 984)]),
    ("profiles", &[Escape, Click(72, 24)]),
    ("branch", &[Escape, Click(838, 77)]),
    ("settings", &[Escape, Click(1572, 24), Wait(500)]),
    ("settings-profile", &[Click(143, 170)]),
    ("settings-edit", &[Click(143, 254)]),
    ("settings-tools", &[Click(143, 296)]),
    ("settings-ai", &[Click(143, 338)]),
    ("settings-accounts", &[Click(143, 380)]),
    ("repositories", &[Escape, Click(157, 24), Wait(1000)]),
    ("clone", &[Click(1250, 107), Wait(1000)]),
    ("clone-account", &[Click(399, 302), Wait(500)]),
    ("conflict", &[Escape, Click(236, 25), Wait(1000)]),
    ("solving", &[Each((1458, 276), (1135, 276)), Wait(1500)]),
    ("empty", &[Escape, Click(372, 25), Wait(1000)]),
    ("closed", &[Click(451, 25), Wait(1000)]),
];

/// Repositories for one program alone, made again for each run: `stopped` in a
/// rebase, `empty`, and `shop` with a file that has seen some changes.
fn repositories(place: &Place, kind: Kind) -> Done<[String; 3]> {
    let name = format!("runs/{}-pages-world", kind.name());
    let folder = place.world.join(&name);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    for part in ["shop", "stopped", "empty", "origin.git"] {
        copy(&place.world.join("small").join(part), &folder.join(part))
            .map_err(|e| format!("copying: {e}"))?;
    }
    let (shop, config) = (folder.join("shop"), place.world.join("gitconfig"));
    let file = shop.join("prices.ts");
    let lines = |name: &str| -> String {
        (1..=60)
            .map(|n| {
                format!(
                    "export const price{n} = {}({n} * 1.23); // of part {n}\n",
                    if n == 10 { name } else { "round" }
                )
            })
            .collect()
    };
    let write = |text: String| std::fs::write(&file, text).map_err(|e| e.to_string());
    let run = |what: &[&str]| git(&shop, &config, what).then_some(()).ok_or(format!("git {what:?} failed"));
    write(lines("round"))?;
    run(&["add", "prices.ts"])?;
    run(&["commit", "-q", "-m", "Know the prices", "--", "prices.ts"])?;
    write(lines("roundUp"))?;
    run(&["commit", "-q", "-m", "Round one of them up", "--", "prices.ts"])?;
    write(lines("roundDown"))?;
    run(&["branch", "old", "v1.0~3"])?;
    run(&["update-ref", "refs/remotes/origin/keep-cart", "main"])?;
    run(&["remote", "set-url", "origin", &format!("{HOST}/example/shop.git")])?;
    Ok(["stopped", "empty", "shop"].map(|repo| format!("{name}/{repo}")))
}

fn act(program: &Program, act: &Act) {
    match *act {
        Click(x, y) => drop(program.click(x, y)),
        Right(x, y) => program.right_click(x, y),
        Each(web, native) => {
            let (x, y) = if program.kind == Kind::Web { web } else { native };
            program.click(x, y);
        }
        Escape => drop(program.key(27)),
        Wait(time) => sleep(time),
    }
    sleep(700);
}

impl Gate {
    pub fn pages(&mut self, _: usize, kind: Kind) -> Done<Value> {
        let mut value = json!({ "part": "pages" });
        let repos = repositories(&self.place, kind)?;
        let repos: Vec<&str> = repos.iter().map(String::as_str).collect();
        let settings = format!(
            "\n[hosting]\ngithub_base_url = '{HOST}'\n\n[jira]\nsite_url = '{HOST}'\n\n\
             [ai]\nactive = 'Example AI'\nuser_instructions = ''\n\n\
             [[ai.providers]]\nname = 'Example AI'\nbase_url = '{HOST}/ai'\nmodels = ['one']\n"
        );
        let program = {
            let mut scene = self.scene(kind, "pages", &repos);
            (scene.settings, scene.vars) = (&settings, vec![("NO_PROXY", "127.0.0.1".into())]);
            scene.open()?
        };
        sleep(30_000);
        value["memory_before"] = program.memory();
        for (index, (name, acts)) in PAGES.iter().enumerate() {
            for one in *acts {
                act(&program, one);
            }
            self.keep(&program, &format!("page-{:02}-{name}", index + 1))?;
        }
        value["pages"] = json!(PAGES.len());
        sleep(30_000);
        value["memory_after"] = program.memory();
        let grown = ["private_mb", "private_ws_mb"].map(|name| {
            let of = |when: &str| value[when][name].as_f64().unwrap_or(0.);
            crate::program::round(of("memory_after") - of("memory_before"))
        });
        value["grown"] = json!({ "private_mb": grown[0], "private_ws_mb": grown[1] });
        let scene = self.scene(kind, "pages", &[]);
        self.end(&scene, program, &mut value)?;
        Ok(value)
    }
}
