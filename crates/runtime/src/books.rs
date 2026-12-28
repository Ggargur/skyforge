//! Reading books: what reading a `BOOK` does to the reader, and which
//! books the player has read.
//!
//! The game opens the book menu; the runtime is told a book was read
//! ([`crate::Runtime::read_book`]) and answers what came of it
//! ([`BookRead`]):
//!
//! - **Skill books** (`DATA` flag 0x01, the skill's actor value index):
//!   the first read raises the skill one level (UESP: "awards sufficient
//!   experience to raise the skill to the next level"); another read, or
//!   a skill at 100, gives nothing. The skill-up is announced like any
//!   other ([`crate::Runtime::take_skill_ups`]).
//! - **Spell tomes** (flag 0x04, the spell): read from the inventory, a
//!   tome the reader does not know teaches its spell and is used up (one
//!   is taken from the reader); one it knows stays, and
//!   [`BookRead::already_known`] says so. A tome cannot be read (CK wiki
//!   "Book"): activating one picks it up, and the game takes one from a
//!   container rather than read it there. A read told of one elsewhere
//!   teaches nothing.
//! - **Notes** and other books only show their text.
//!
//! Every read marks the book read ([`crate::Runtime::is_book_read`]; a
//! skill book counts once, its skill-up with it). The read books are
//! saved ([`BooksSnapshot`]).
//!
//! Scripts hear of it: `OnRead()` goes to the book's reference (the one
//! in the world, or the one the reader holds), and a book read from the
//! inventory is also equipped for the moment, as the CK wiki has it for
//! `OnEquipped` ("reading a book counts as equipping it"): the reader's
//! `OnObjectEquipped(book, ref)` and the reference's
//! `OnEquipped(reader)`.
//!
//! # Unverified choices
//!
//! - The skill-up keeps the experience the skill had towards its next
//!   level (the original adds a level's worth of experience).
//! - That the container menu takes a tome where it would read a book.
//! - The equip events for a book read from the inventory, and no
//!   `OnUnequipped` after.

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_world::items::BookLesson;

use sky_papyrus::Value;

use crate::barter::SkillUp;
use crate::natives::lock;
use crate::state::State;

/// Books remembered as read at most.
pub const MAX_READ: usize = 65_536;

/// The highest a skill goes.
const MAX_SKILL: f32 = 100.0;

/// Where the book read is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFrom {
    /// In the reader's inventory.
    Inventory,
    /// This reference, where it lies.
    World(GlobalFormId),
    /// In this container's (or body's) inventory.
    Container(GlobalFormId),
}

/// What reading a book came to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BookRead {
    /// Never read before.
    pub first: bool,
    /// A skill book raised its skill to this.
    pub skill_up: Option<SkillUp>,
    /// A tome taught this spell (and was used up).
    pub learned: Option<GlobalFormId>,
    /// A tome whose spell the reader knew already.
    pub already_known: Option<GlobalFormId>,
    /// One of the book was taken from the reader (a tome that taught).
    pub consumed: bool,
}

/// Saved reading state ([`crate::RuntimeSnapshot::books`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BooksSnapshot {
    /// The books the player has read, sorted.
    pub read: Vec<GlobalFormId>,
}

#[derive(Debug, Default)]
pub(crate) struct BooksData {
    pub(crate) read: BTreeSet<GlobalFormId>,
}

impl BooksSnapshot {
    /// Whether a save may hold this: what a decoder refuses. More than
    /// [`MAX_READ`] books and a book twice (the list is sorted).
    /// [`crate::Runtime::restore`] keeps the first [`MAX_READ`] instead.
    pub fn check(&self) -> Result<(), String> {
        if self.read.len() > MAX_READ {
            return Err(format!("{} books read", self.read.len()));
        }
        if self.read.windows(2).any(|w| w[0] >= w[1]) {
            return Err("a book read twice".into());
        }
        Ok(())
    }
}

impl BooksData {
    pub(crate) fn snapshot(&self) -> BooksSnapshot {
        BooksSnapshot {
            read: self.read.iter().copied().collect(),
        }
    }

    pub(crate) fn restore(&mut self, s: &BooksSnapshot) {
        self.read = s.read.iter().copied().take(MAX_READ).collect();
    }
}

impl State {
    /// Whether the player has read `book`.
    pub fn is_book_read(&self, book: GlobalFormId) -> bool {
        self.books.read.contains(&book)
    }

    /// `reader` read `book` (see the module docs). Only the player's
    /// reads count; any other reader's come to nothing.
    pub fn read_book(
        &mut self,
        reader: GlobalFormId,
        book: GlobalFormId,
        from: ReadFrom,
    ) -> BookRead {
        let mut out = BookRead::default();
        if reader != self.player {
            return out;
        }
        let Some(info) = self.world.book_info(book) else {
            return out;
        };
        out.first = !self.books.read.contains(&book);
        // Counted only when it is remembered, so never twice. TODO
        // (unverified): whether notes count as books.
        let new = out.first && self.books.read.len() < MAX_READ;
        if new {
            self.books.read.insert(book);
            self.increment_stat("Books Read", 1);
            if matches!(info.teaches, BookLesson::Skill(_)) {
                self.increment_stat("Skill Books Read", 1);
            }
        }
        match info.teaches {
            BookLesson::Nothing => {}
            BookLesson::Skill(av) => {
                if out.first {
                    out.skill_up = self.raise_skill(reader, av);
                }
            }
            BookLesson::Spell(spell) => {
                if from == ReadFrom::Inventory {
                    if self.has_spell(reader, spell) == Some(true) {
                        out.already_known = Some(spell);
                    } else if self.add_spell(reader, spell) {
                        out.learned = Some(spell);
                        self.increment_stat("Spells Learned", 1);
                        out.consumed = self.remove_item(reader, book, 1) > 0;
                    }
                }
            }
        }
        out
    }

    /// Raises the skill with actor value index `av` one level (not past
    /// 100); the skill-up, announced like a used skill's.
    fn raise_skill(&mut self, actor: GlobalFormId, av: u32) -> Option<SkillUp> {
        let name = crate::conditions::actor_value_name(i32::try_from(av).ok()?)?;
        let level = self.av_base(actor, name)?;
        if level >= MAX_SKILL {
            return None;
        }
        let level = (level.floor() + 1.0).min(MAX_SKILL);
        if self.raise_skill_to(actor, name, level) == 0 {
            return None;
        }
        self.barter.skill_ups.back().cloned()
    }
}

impl crate::runtime::Runtime {
    /// Whether the player has read `book`.
    pub fn is_book_read(&self, book: GlobalFormId) -> bool {
        lock(&self.shared).is_book_read(book)
    }

    /// `reader` read `book` (see the module docs): what came of it. The
    /// scripts are told (`OnRead`, and the equip events for a book read
    /// from the inventory).
    pub fn read_book(
        &mut self,
        reader: GlobalFormId,
        book: GlobalFormId,
        from: ReadFrom,
    ) -> BookRead {
        let (read, item_ref, player) = {
            let mut st = lock(&self.shared);
            // Before the read: a tome that teaches is used up by it.
            let item_ref = match from {
                ReadFrom::World(r) => Some(r),
                ReadFrom::Inventory => st.held_ref(reader, book),
                ReadFrom::Container(c) => st.held_ref(c, book),
            };
            let read = st.read_book(reader, book, from);
            (read, item_ref, st.player)
        };
        if reader != player {
            return read;
        }
        let value = |rt: &Self, id: Option<GlobalFormId>| {
            id.map_or(Value::None, |id| lock(&rt.shared).form_value(id))
        };
        if from == ReadFrom::Inventory {
            let args = vec![value(self, Some(book)), value(self, item_ref)];
            self.send_event(reader, "OnObjectEquipped", args);
            if let Some(r) = item_ref {
                let args = vec![value(self, Some(reader))];
                self.send_event(r, "OnEquipped", args);
            }
        }
        if let Some(r) = item_ref {
            self.send_event(r, "OnRead", Vec::new());
        }
        read
    }
}
