//! Everything that can be done, in random order, beside a second and much
//! simpler account of what the file has to be: each letter of the result, with
//! the line end it has in the file. A fault in one of a hundred runs is found.

use std::ops::Range;

use gud_merge::{marker_size_in, Edit, End, Merge, Refused, Side, State, MARKER};

const RUNS: u64 = 30_000;

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((n ^ (n >> 31)) % end.max(1) as u64) as usize
    }
}

const LINES: &[&str] = &["", "a", "bb", "é🦀", "<<<<<<", "======== x", "=======x", "  ", "q\r"];
const TYPED: &[&str] = &[
    "",
    "",
    "x",
    "é",
    "\n",
    " ",
    "1\n2",
    "p\r\nq",
    "e\n",
    "\r",
    "\n=======\n",
    "\n<<<<<<<< y\n",
    "\n<<<<<<< HEAD\n1\n=======\n2\n>>>>>>> x\n",
];
const MARK: char = '\u{feff}';

/// A file with conflicts of all shapes, not only those that Git writes.
fn made_up(random: &mut Random) -> String {
    let ends = random.below(3);
    let mut text = String::new();
    let line = |random: &mut Random, text: &mut String, line: &str| {
        let is_long = ends == 1 || (ends == 2 && random.below(2) == 0);
        text.extend([line, if is_long { "\r\n" } else { "\n" }]);
    };
    let lines = |random: &mut Random, text: &mut String, count: usize| {
        for _ in 0..count {
            let one = LINES[random.below(LINES.len())];
            line(random, text, one);
        }
    };
    if random.below(5) == 0 {
        text.push(MARK);
    }
    for at in 0..1 + random.below(5) {
        let count = [0, 0, 1, 2, 3][random.below(5)];
        lines(random, &mut text, count);
        line(random, &mut text, "<<<<<<< HEAD");
        if at == 0 && random.below(3) == 0 {
            text.push(MARK);
            line(random, &mut text, "m");
        }
        let count = random.below(4);
        lines(random, &mut text, count);
        if random.below(2) == 0 {
            line(random, &mut text, "||||||| base");
            let count = random.below(3);
            lines(random, &mut text, count);
        }
        line(random, &mut text, "=======");
        let count = random.below(4);
        lines(random, &mut text, count);
        line(random, &mut text, ">>>>>>> x");
    }
    let count = [0, 0, 1, 2][random.below(4)];
    lines(random, &mut text, count);
    if random.below(4) == 0 {
        text.truncate(text.trim_end_matches('\n').len().max(text.len() - 1));
        text.truncate(text.strip_suffix('\r').map_or(text.len(), str::len));
    }
    text
}

/// A letter, and for `\n` whether it is `\r\n` in the file.
type Letters = Vec<(char, bool)>;

#[derive(Clone)]
struct Model {
    /// As it was read.
    marked: String,
    letters: Letters,
    /// The conflicts as they were read, from marker to marker.
    blocks: Vec<String>,
    usual: bool,
}

fn long(end: End, usual: bool) -> bool {
    match end {
        End::None => usual,
        end => end == End::CrLf,
    }
}

impl Model {
    fn read(marked: &str) -> Model {
        let usual = marked.matches("\r\n").count() * 2 > marked.matches('\n').count();
        let mut model = Model { marked: marked.into(), letters: vec![], blocks: vec![], usual };
        let mut block: Option<String> = None;
        for line in marked.trim_start_matches(MARK).split_inclusive('\n') {
            if line.starts_with("<<<<<<< ") {
                block = Some(String::new());
            }
            if let Some(text) = &mut block {
                text.push_str(line);
                if line.starts_with(">>>>>>> ") {
                    model.blocks.extend(block.take());
                    model.letters.push(('\n', usual));
                }
                continue;
            }
            let bare = line.strip_suffix("\r\n").or(line.strip_suffix('\n')).unwrap_or(line);
            model.letters.extend(bare.chars().map(|letter| (letter, false)));
            if line.ends_with('\n') {
                model.letters.push(('\n', line.ends_with("\r\n")));
            }
        }
        model
    }

    fn text(&self) -> String {
        self.letters.iter().map(|(letter, _)| letter).collect()
    }

    /// The letter that starts at this byte.
    fn at(&self, byte: usize) -> usize {
        let mut starts = self.letters.iter().scan(0, |next, (letter, _)| {
            *next += letter.len_utf8();
            Some(*next - letter.len_utf8())
        });
        starts.position(|start| start == byte).unwrap_or(self.letters.len())
    }

    fn replace(&mut self, range: Range<usize>, with: Letters) {
        let range = self.at(range.start)..self.at(range.end);
        self.letters.splice(range, with);
    }

    /// Takes over what was decided: `merge` says what, and this says the text.
    fn decide(&mut self, region: Range<usize>, of: &gud_merge::Conflict) {
        let before = self.text();
        let mut new = Letters::new();
        if region.start > 0 && !before[..region.start].ends_with('\n') {
            new.push(('\n', self.usual));
        }
        match &of.state {
            State::Open => new.push(('\n', self.usual)),
            State::Taken { lines } => {
                for (at, (side, line)) in lines.iter().enumerate() {
                    let line = &of.side(*side)[*line as usize];
                    new.extend(line.text.chars().map(|letter| (letter, false)));
                    let is_last = at + 1 == lines.len() && region.end == before.len();
                    if line.end != End::None || !is_last {
                        new.push(('\n', long(line.end, self.usual)));
                    }
                }
            }
            _ => {}
        }
        self.replace(region, new);
    }

    fn typed(&mut self, edit: &Edit) {
        let is_long = |at: usize| self.usual && !edit.text[..at].ends_with('\r');
        let new = edit.text.char_indices().map(|(at, letter)| (letter, letter == '\n' && is_long(at)));
        self.replace(edit.range.clone(), new.collect());
    }

    /// What the file has to be. The places of the conflicts are the only thing
    /// that is believed, and those are checked beside this.
    fn file(&self, merge: &Merge) -> String {
        let mut file = String::new();
        let end = |is_long: bool| if is_long { "\r\n" } else { "\n" };
        let put = |file: &mut String, letters: &[(char, bool)]| {
            letters.iter().for_each(|(letter, is_long)| match letter {
                '\n' => file.push_str(end(*is_long)),
                letter => file.push(*letter),
            });
        };
        let start_line = |file: &mut String| {
            if !file.is_empty() && !file.ends_with('\n') {
                file.push_str(end(self.usual));
            }
        };
        let mut from = 0;
        for (at, block) in self.blocks.iter().enumerate() {
            if merge.conflicts()[at].state != State::Open {
                continue;
            }
            put(&mut file, &self.letters[from..self.at(merge.region(at).start)]);
            start_line(&mut file);
            file.push_str(block);
            from = self.at(merge.region(at).end);
        }
        if from > 0 && from < self.letters.len() {
            start_line(&mut file);
        }
        put(&mut file, &self.letters[from..]);
        file
    }
}

fn unmarked(text: &str) -> &str {
    text.trim_start_matches(MARK)
}

impl Model {
    /// The file with markers as short as they were read, without its mark.
    fn shortened(&self, file: &str) -> String {
        let size = marker_size_in(file, &[&self.marked], MARKER);
        let is_marker = |line: &str| {
            let count = line.bytes().take_while(|byte| *byte == line.as_bytes()[0]).count();
            let is_alone = matches!(line.as_bytes().get(count), None | Some(b' ' | b'\r' | b'\n'));
            count == size && is_alone && line.starts_with(['<', '|', '=', '>'])
        };
        let short =
            |line: &'_ str| if is_marker(line) { line[size - MARKER..].to_owned() } else { line.into() };
        unmarked(file).split_inclusive('\n').map(short).collect()
    }
}

/// The places follow each other, and the file is what it has to be, also when
/// it is saved and read again.
fn check(merge: &Merge, model: &Model) {
    let text = model.text();
    assert_eq!(merge.result(), text);
    let (mut from, mut pieces) = (0, vec![0]);
    for (at, conflict) in merge.conflicts().iter().enumerate() {
        let region = merge.region(at);
        assert!(from <= region.start && region.end <= text.len(), "{at} is at {region:?}, after {from}");
        let own = text.get(region.clone()).expect("a place cuts a letter");
        if conflict.state == State::Open {
            assert!(!own.is_empty() && own.trim().is_empty(), "{at} is open, with {own:?}");
            pieces.extend([region.start, region.end]);
        }
        from = region.end;
    }
    let file = merge.file();
    pieces.push(text.len());
    // Somebody can have written something that looks like a marker of Git.
    let is_marker = |line: &str| {
        let bare = line.trim_start_matches(['<', '|', '=', '>']);
        let count = line.len() - bare.len();
        let is_one = line.bytes().take(count).all(|byte| byte == line.as_bytes()[0]);
        // Longer ones only when they could start a conflict.
        let is_long = count > MARKER && line.starts_with('<');
        (count == MARKER || is_long) && is_one && (bare.is_empty() || bare.starts_with([' ', '\r']))
    };
    let mut others = pieces.chunks(2).flat_map(|piece| text[piece[0]..piece[1]].split('\n'));
    let could_be_longer = merge.open() > 0 && others.any(is_marker);
    let size = marker_size_in(&file, &[&model.marked], MARKER);
    assert!(size == MARKER || could_be_longer, "{file:?}");
    assert_eq!(model.shortened(&file), unmarked(&model.file(merge)));
    if merge.open() == 0 {
        return;
    }
    let again = Merge::read(&file, size).unwrap();
    assert_eq!((again.conflicts().len(), again.file()), (merge.open(), file));
    let open = merge.conflicts().iter().filter(|conflict| conflict.state == State::Open);
    // The first one can have come to the start of the file, or have been there.
    let bare = |conflict: &gud_merge::Conflict| {
        let mut conflict = conflict.clone();
        let sides = [Some(&mut conflict.ours), Some(&mut conflict.theirs), conflict.base.as_mut()];
        for first in sides.into_iter().flatten().filter_map(|lines| lines.first_mut()) {
            first.text = unmarked(&first.text).to_owned();
        }
        conflict
    };
    for (at, (again, conflict)) in again.conflicts().iter().zip(open).enumerate() {
        match at {
            0 => assert_eq!(bare(again), bare(conflict)),
            _ => assert_eq!(again, conflict),
        }
    }
}

fn type_something(random: &mut Random, merge: &mut Merge, model: &mut Model) -> String {
    let before = merge.clone();
    let text = model.text();
    let spots: Vec<usize> = (0..=text.len()).filter(|at| text.is_char_boundary(*at)).collect();
    // The borders of conflicts more often than others.
    let spot = |random: &mut Random| {
        let region = before.region(random.below(before.conflicts().len()));
        [spots[random.below(spots.len())], spots[random.below(spots.len())], region.start, region.end]
            [random.below(4)]
    };
    let from = spot(random);
    let to = match random.below(4) {
        0 => spot(random),
        1 => spots.iter().copied().find(|spot| *spot > from).unwrap_or(from),
        2 => spots.iter().copied().rfind(|spot| *spot < from).unwrap_or(from),
        _ => from,
    };
    let (range, with) = (from.min(to)..from.max(to), TYPED[random.below(TYPED.len())]);
    let what = format!("type {range:?} {with:?}");
    let states = |merge: &Merge| merge.conflicts().iter().map(|of| of.state.clone()).collect::<Vec<_>>();
    let typed = match merge.typed(range.clone(), with) {
        Ok(typed) => typed,
        Err(refused) => {
            let Refused::Open(at) = refused else { panic!("{what}: {refused:?}") };
            assert!(text[range].trim().is_empty() && with.trim().is_empty(), "{what}");
            assert_eq!(before.conflicts()[at].state, State::Open);
            assert_eq!((merge.result(), states(merge)), (before.result(), states(&before)));
            return what;
        }
    };
    if !(range.is_empty() && with.is_empty()) {
        assert_eq!(typed.edit.range, range, "{what}");
        let added = typed.edit.text.strip_prefix(with).unwrap();
        assert!(added.is_empty() || (added == "\n" && !range.is_empty()), "{what}: {:?}", typed.edit);
    }
    model.typed(&typed.edit);
    for (at, (was, is)) in states(&before).iter().zip(states(merge)).enumerate() {
        assert_eq!(*was == State::Open && is != State::Open, typed.solved.contains(&at), "{what}");
        let region = before.region(at);
        if range.end <= region.start && !range.is_empty() && *was == State::Open {
            assert_eq!(is, State::Open, "{what}: only something before {at} was changed");
        }
        if range.end < region.start || range.start > region.end || typed.edit == Edit::default() {
            assert_eq!(*was, is, "{what}: {at} was not touched");
            assert_eq!(merge.result()[merge.region(at)], text[region], "{what}: the place of {at}");
        }
    }
    what
}

fn run(seed: u64, log: &mut Vec<String>) {
    let mut random = Random(seed);
    let marked = made_up(&mut random);
    log.push(format!("{marked:?}"));
    let mut merge = Merge::read(&marked, MARKER).unwrap();
    let mut model = Model::read(&marked);
    assert_eq!(merge.file(), marked);
    check(&merge, &model);
    let mut past: Vec<(Model, Vec<gud_merge::Conflict>)> = vec![(model.clone(), merge.conflicts().to_vec())];
    for _ in 0..1 + random.below(12) {
        let at = random.below(model.blocks.len());
        let side = [Side::Ours, Side::Theirs][random.below(2)];
        let count = merge.conflicts()[at].side(side).len() as u32;
        let line = random.below(count as usize + 1) as u32;
        let before = merge.clone();
        let one = |edit: Edit, merge: &Merge, model: &mut Model| {
            if merge.conflicts()[at].state == before.conflicts()[at].state {
                return assert_eq!(edit, Edit::default());
            }
            assert_eq!(edit.range, before.region(at));
            model.decide(before.region(at), &merge.conflicts()[at]);
        };
        match random.below(12) {
            0 => {
                log.push(format!("tick {at} {side:?}"));
                one(merge.tick(at, side, 0..count, true), &merge, &mut model);
            }
            1 => {
                let on = random.below(3) > 0;
                log.push(format!("tick {at} {side:?} {line} {on}"));
                one(merge.tick(at, side, line..line + 1, on), &merge, &mut model);
            }
            2 => {
                log.push(format!("neither {at}"));
                one(merge.take_neither(at), &merge, &mut model);
            }
            3 => {
                log.push(format!("reopen {at}"));
                one(merge.reopen(at), &merge, &mut model);
            }
            4 => {
                log.push(format!("swap {at}"));
                one(merge.swap(at).unwrap_or_default(), &merge, &mut model);
            }
            5 => {
                log.push(format!("all {side:?}"));
                let mut text = model.text();
                let edit = merge.take_all(side);
                text.replace_range(edit.range, &edit.text);
                assert_eq!(text, merge.result());
                // The same as one after the other.
                let mut step = before.clone();
                for at in 0..model.blocks.len() {
                    if step.conflicts()[at].state == State::Open {
                        model.decide(step.region(at), &merge.conflicts()[at]);
                        step.tick(at, side, 0..u32::MAX, true);
                    }
                }
                assert_eq!((step.file(), step.conflicts()), (merge.file(), merge.conflicts()));
                assert_eq!(merge.open(), 0);
            }
            way @ 6..=7 => {
                log.push(["undo", "redo"][way - 6].into());
                let mut text = model.text();
                let edit = if way == 6 { merge.undo() } else { merge.redo() };
                if let Some(edit) = edit {
                    text.replace_range(edit.range, &edit.text);
                    let is_same = |(model, conflicts): &&(Model, Vec<_>)| {
                        model.text() == text
                            && conflicts == merge.conflicts()
                            && unmarked(&model.file(&merge)) == model.shortened(&merge.file())
                    };
                    model = past.iter().rfind(is_same).expect("something that was there").0.clone();
                }
            }
            _ => log.push(type_something(&mut random, &mut merge, &mut model)),
        }
        check(&merge, &model);
        past.push((model.clone(), merge.conflicts().to_vec()));
    }
    while merge.undo().is_some() {}
    assert_eq!(merge.file(), marked, "all undone");
}

#[test]
fn whatever_is_done_the_file_is_what_it_has_to_be() {
    for seed in 0..RUNS {
        let mut log = Vec::new();
        let run = std::panic::AssertUnwindSafe(|| run(seed, &mut log));
        if std::panic::catch_unwind(run).is_err() {
            panic!("run {seed}:\n{}", log.join("\n"));
        }
    }
}
