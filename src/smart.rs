//! Smart playlists: lists that fill themselves with the songs that fit
//! their rules.

use std::{
    cmp::Reverse,
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::{Value, json};

use crate::{
    library::Song,
    records::{DAY, Record, now},
};

/// Everything a rule can look at.
pub struct Facts<'a> {
    pub song: &'a Song,
    pub record: Record,
    pub album_stars: u8,
}

impl Facts<'_> {
    /// iTunes knows better than the disk how long you have had a song.
    fn added(&self) -> u64 {
        match self.record.added {
            0 => self.song.added,
            added => added,
        }
    }
}

/// What a rule is about. The names also go in the file, so they must stay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Title,
    Artist,
    Album,
    Genre,
    Year,
    Stars,
    AlbumStars,
    Plays,
    LastPlayed,
    Added,
    Length,
    File,
}

/// How a rule compares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    Contains,
    ContainsNot,
    Is,
    IsNot,
    AtLeast,
    AtMost,
    InTheLast,
    NotInTheLast,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Stars,
    Date,
}

impl Field {
    pub const ALL: [Self; 12] = [
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Genre,
        Self::Year,
        Self::Stars,
        Self::AlbumStars,
        Self::Plays,
        Self::LastPlayed,
        Self::Added,
        Self::Length,
        Self::File,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::Genre => "Genre",
            Self::Year => "Year",
            Self::Stars => "Rating",
            Self::AlbumStars => "Album rating",
            Self::Plays => "Plays",
            Self::LastPlayed => "Last played",
            Self::Added => "Added",
            Self::Length => "Length",
            Self::File => "Folder and file",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Title | Self::Artist | Self::Album | Self::Genre | Self::File => Kind::Text,
            Self::Year | Self::Plays | Self::Length => Kind::Number,
            Self::Stars | Self::AlbumStars => Kind::Stars,
            Self::LastPlayed | Self::Added => Kind::Date,
        }
    }

    /// The tests that make sense for it, the most useful one first.
    pub fn tests(self) -> &'static [Test] {
        match self.kind() {
            Kind::Text => &[Test::Contains, Test::ContainsNot, Test::Is, Test::IsNot],
            Kind::Number | Kind::Stars => &[Test::AtLeast, Test::AtMost, Test::Is, Test::IsNot],
            Kind::Date => &[Test::InTheLast, Test::NotInTheLast],
        }
    }

    /// What the number of a rule counts.
    pub fn unit(self) -> &'static str {
        match self {
            Self::LastPlayed | Self::Added => "days",
            Self::Length => "minutes",
            _ => "",
        }
    }
}

impl Test {
    const ALL: [Self; 8] = [
        Self::Contains,
        Self::ContainsNot,
        Self::Is,
        Self::IsNot,
        Self::AtLeast,
        Self::AtMost,
        Self::InTheLast,
        Self::NotInTheLast,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::ContainsNot => "does not contain",
            Self::Is => "is",
            Self::IsNot => "is not",
            Self::AtLeast => "is at least",
            Self::AtMost => "is at most",
            Self::InTheLast => "is in the last",
            Self::NotInTheLast => "is not in the last",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rule {
    pub field: Field,
    pub test: Test,
    /// As you typed it.
    pub value: String,
}

impl Rule {
    pub fn new(field: Field, test: Test, value: &str) -> Self {
        Self {
            field,
            test,
            value: value.to_owned(),
        }
    }

    pub fn set_field(&mut self, field: Field) {
        if field.kind() != self.field.kind() {
            self.test = field.tests()[0];
            self.value = match field.kind() {
                Kind::Text => "",
                Kind::Number => "1",
                Kind::Stars => "4",
                Kind::Date => "30",
            }
            .to_owned();
        }
        self.field = field;
    }

    pub fn number(&self) -> Option<f64> {
        // Half of the world writes 2,5 instead of 2.5.
        self.value.trim().replace(',', ".").parse().ok()
    }

    fn fits(&self, facts: &Facts) -> bool {
        let Facts { song, record, .. } = facts;
        let file = song.path.to_string_lossy();
        let text = |text: &str| {
            let (text, wanted) = (text.to_lowercase(), self.value.trim().to_lowercase());
            match self.test {
                Test::Is => text == wanted,
                Test::IsNot => text != wanted,
                Test::ContainsNot => wanted.is_empty() || !text.contains(&wanted),
                _ => text.contains(&wanted),
            }
        };
        let number = |number: f64| match (self.number(), self.test) {
            (None, _) => true, // nothing to compare with yet
            (Some(wanted), Test::AtLeast) => number >= wanted,
            (Some(wanted), Test::AtMost) => number <= wanted,
            (Some(wanted), Test::IsNot) => (number - wanted).abs() > 0.5,
            (Some(wanted), _) => (number - wanted).abs() <= 0.5,
        };
        let date = |then: u64| {
            let Some(days) = self.number() else {
                return true;
            };
            let since = now().saturating_sub((days * DAY as f64) as u64);
            (then >= since) == (self.test == Test::InTheLast)
        };
        match self.field {
            Field::Title => text(&song.title),
            Field::Artist => text(&song.artist) || self.is_positive() && text(&song.album_artist),
            Field::Album => text(&song.album),
            Field::Genre => text(&song.genre),
            Field::File => text(&file),
            Field::Year => number(song.year.into()),
            Field::Stars => number(record.stars.into()),
            Field::AlbumStars => number(facts.album_stars.into()),
            Field::Plays => number(record.plays.into()),
            Field::Length => number(song.duration.as_secs_f64() / 60.0),
            Field::LastPlayed => date(record.last_played),
            Field::Added => date(facts.added()),
        }
    }

    fn is_positive(&self) -> bool {
        matches!(self.test, Test::Is | Test::Contains)
    }
}

/// Which songs come first, and which stay when there is a limit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrange {
    Artist,
    Title,
    BestRated,
    MostPlayed,
    LeastPlayed,
    LastPlayed,
    LongestAgo,
    LastAdded,
    Random,
}

impl Arrange {
    pub const ALL: [Self; 9] = [
        Self::Artist,
        Self::Title,
        Self::BestRated,
        Self::MostPlayed,
        Self::LeastPlayed,
        Self::LastPlayed,
        Self::LongestAgo,
        Self::LastAdded,
        Self::Random,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Artist => "artist and album",
            Self::Title => "title",
            Self::BestRated => "best rated first",
            Self::MostPlayed => "most played first",
            Self::LeastPlayed => "least played first",
            Self::LastPlayed => "last played first",
            Self::LongestAgo => "longest ago played first",
            Self::LastAdded => "last added first",
            Self::Random => "random, new every day",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct SmartList {
    pub name: String,
    /// Must a song fit all rules, or is one enough?
    pub all: bool,
    pub rules: Vec<Rule>,
    pub arrange: Arrange,
    pub limit: Option<usize>,
}

impl SmartList {
    fn new(name: &str, rule: Rule, arrange: Arrange, limit: Option<usize>) -> Self {
        Self {
            name: name.to_owned(),
            all: true,
            rules: vec![rule],
            arrange,
            limit,
        }
    }

    /// A fresh one to edit.
    pub fn fresh() -> Self {
        let rule = Rule::new(Field::Stars, Test::AtLeast, "4");
        Self::new("My smart playlist", rule, Arrange::Artist, None)
    }

    /// What you start with.
    pub fn examples() -> Vec<Self> {
        let rule = Rule::new;
        vec![
            Self::new(
                "Top rated",
                rule(Field::Stars, Test::AtLeast, "4"),
                Arrange::BestRated,
                None,
            ),
            Self::new(
                "Most played",
                rule(Field::Plays, Test::AtLeast, "1"),
                Arrange::MostPlayed,
                Some(50),
            ),
            Self::new(
                "Recently played",
                rule(Field::LastPlayed, Test::InTheLast, "14"),
                Arrange::LastPlayed,
                None,
            ),
            Self::new(
                "Recently added",
                rule(Field::Added, Test::InTheLast, "30"),
                Arrange::LastAdded,
                None,
            ),
            Self::new(
                "Never played",
                rule(Field::Plays, Test::Is, "0"),
                Arrange::Artist,
                None,
            ),
            Self::new(
                "Not rated yet",
                rule(Field::Stars, Test::Is, "0"),
                Arrange::Artist,
                None,
            ),
        ]
    }

    fn fits(&self, facts: &Facts) -> bool {
        let mut rules = self.rules.iter();
        match self.all || self.rules.is_empty() {
            true => rules.all(|rule| rule.fits(facts)),
            false => rules.any(|rule| rule.fits(facts)),
        }
    }

    /// Picks from all songs. Returns their positions, in order.
    pub fn pick(&self, songs: &[Facts]) -> Vec<usize> {
        let mut found: Vec<usize> = (0..songs.len()).filter(|&i| self.fits(&songs[i])).collect();
        let song = |i: usize| songs[i].song;
        let record = |i: usize| &songs[i].record;
        // Songs that are equal otherwise end up sorted like this.
        found.sort_by_cached_key(|&i| {
            let song = song(i);
            (
                song.album_artist.to_lowercase(),
                (song.year, song.album.to_lowercase()),
                (song.disc, song.track),
                song.path.clone(),
            )
        });
        match self.arrange {
            Arrange::Artist => {}
            Arrange::Title => found.sort_by_cached_key(|&i| song(i).title.to_lowercase()),
            Arrange::BestRated => found.sort_by_key(|&i| Reverse(record(i).stars)),
            Arrange::MostPlayed => found.sort_by_key(|&i| Reverse(record(i).plays)),
            Arrange::LeastPlayed => found.sort_by_key(|&i| record(i).plays),
            Arrange::LastPlayed => found.sort_by_key(|&i| Reverse(record(i).last_played)),
            Arrange::LongestAgo => found.sort_by_key(|&i| record(i).last_played),
            Arrange::LastAdded => found.sort_by_key(|&i| Reverse(songs[i].added())),
            // Not really random, or the list would change while you look.
            Arrange::Random => found.sort_by_cached_key(|&i| {
                let mut hasher = DefaultHasher::new();
                (&song(i).path, now() / DAY).hash(&mut hasher);
                hasher.finish()
            }),
        }
        found.truncate(self.limit.unwrap_or(usize::MAX));
        found
    }

    // ----- The file -----

    pub fn to_json(&self) -> Value {
        let rules = self.rules.iter().map(|rule| {
            json!({
                "field": rule.field.name(),
                "test": rule.test.name(),
                "value": rule.value,
            })
        });
        json!({
            "name": self.name,
            "match_all": self.all,
            "rules": rules.collect::<Value>(),
            "arrange": self.arrange.name(),
            "limit": self.limit,
        })
    }

    /// Rules that this version doesn't know are left out.
    pub fn from_json(value: &Value) -> Option<Self> {
        let rules = value["rules"].as_array()?.iter().filter_map(|rule| {
            let (field, test) = (rule["field"].as_str()?, rule["test"].as_str()?);
            let field = Field::ALL.into_iter().find(|f| f.name() == field)?;
            let test = Test::ALL.into_iter().find(|t| t.name() == test)?;
            field
                .tests()
                .contains(&test)
                .then(|| Rule::new(field, test, rule["value"].as_str().unwrap_or_default()))
        });
        let arrange = value["arrange"].as_str().unwrap_or_default();
        let arrange = Arrange::ALL.into_iter().find(|a| a.name() == arrange);
        Some(Self {
            name: value["name"].as_str()?.to_owned(),
            all: value["match_all"].as_bool().unwrap_or(true),
            rules: rules.collect(),
            arrange: arrange.unwrap_or(Arrange::Artist),
            limit: value["limit"].as_u64().map(|limit| limit as usize),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Songs called 0, 1, 2 and so on, with this many stars and plays.
    fn pick(list: &SmartList, records: &[(u8, u32, u64)]) -> Vec<usize> {
        let songs: Vec<Song> = (0..records.len())
            .map(|i| Song {
                path: format!("/{i}.mp3").into(),
                title: i.to_string(),
                genre: if i % 2 == 0 { "Hard Rock" } else { "Jazz" }.to_owned(),
                duration: Duration::from_secs(60 * i as u64),
                ..Song::default()
            })
            .collect();
        let facts = songs
            .iter()
            .zip(records)
            .map(|(song, &(stars, plays, last))| {
                let mut record = Record::default();
                (record.stars, record.plays, record.last_played) = (stars, plays, last);
                Facts {
                    song,
                    record,
                    album_stars: 0,
                }
            });
        list.pick(&facts.collect::<Vec<_>>())
    }

    #[test]
    fn the_examples_pick_the_right_songs() {
        let day = |ago: u64| now() - ago * DAY;
        let songs = [
            (5, 3, day(1)),
            (0, 0, 0),
            (4, 9, day(40)),
            (2, 1, day(3)),
            (0, 0, 0),
        ];
        let picked: Vec<_> = SmartList::examples()
            .iter()
            .map(|list| pick(list, &songs))
            .collect();
        assert_eq!(picked[0], [0, 2]);
        assert_eq!(picked[1], [2, 0, 3]);
        assert_eq!(picked[2], [0, 3]);
        assert!(picked[3].is_empty());
        assert_eq!(picked[4], [1, 4]);
        assert_eq!(picked[5], [1, 4]);
    }

    #[test]
    fn rules_can_be_combined() {
        let mut list = SmartList::fresh();
        list.rules = vec![
            Rule::new(Field::Genre, Test::Contains, "rock"),
            Rule::new(Field::Plays, Test::AtLeast, "2"),
        ];
        let songs = [(0, 5, 0), (0, 5, 0), (0, 0, 0), (0, 0, 0)];
        assert_eq!(pick(&list, &songs), [0]);
        list.all = false;
        assert_eq!(pick(&list, &songs), [0, 1, 2]);
        list.limit = Some(2);
        assert_eq!(pick(&list, &songs), [0, 1]);
        list.rules.clear();
        list.limit = None;
        assert_eq!(pick(&list, &songs), [0, 1, 2, 3]);
        list.rules = vec![Rule::new(Field::Length, Test::AtLeast, "2,5")];
        assert_eq!(pick(&list, &songs), [3]);
        list.rules = vec![Rule::new(Field::LastPlayed, Test::NotInTheLast, "7")];
        assert_eq!(pick(&list, &songs).len(), 4);
    }

    #[test]
    fn changing_the_field_keeps_the_rule_sensible() {
        for from in Field::ALL {
            for to in Field::ALL {
                let mut rule = Rule::new(from, from.tests()[1], "3");
                rule.set_field(to);
                assert!(to.tests().contains(&rule.test));
            }
        }
    }
}
