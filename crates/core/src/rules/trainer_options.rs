//! Predefined trainer-sheet choices transcribed from the Pokémon Tabletop
//! United 1.05 core rulebook.
//!
//! These are reference choices, not persisted enums. Trainer sheets keep their
//! existing free-form strings so custom backgrounds, homebrew classes, and
//! qualified edges such as `Basic Skills: Intuition` remain valid JSON.

/// One selectable rulebook value and its sheet category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainerChoice {
    /// The exact value written to the trainer sheet when selected.
    pub name: &'static str,
    /// Rulebook section used to group the choice in the picker.
    pub category: &'static str,
    /// Optional rules text associated with the choice. Sample backgrounds use
    /// this for their rank-up/rank-down instructions.
    pub rule_text: &'static str,
}

impl TrainerChoice {
    /// Create a choice without additional rules text.
    pub const fn new(name: &'static str, category: &'static str) -> Self {
        Self {
            name,
            category,
            rule_text: "",
        }
    }

    /// Create a choice with associated rules text.
    pub const fn with_rule_text(
        name: &'static str,
        category: &'static str,
        rule_text: &'static str,
    ) -> Self {
        Self {
            name,
            category,
            rule_text,
        }
    }
}

/// The eleven sample backgrounds on rulebook page 14. Page 13 explicitly
/// permits custom backgrounds with GM approval, so these are not an exhaustive
/// restriction on the persisted `background` string.
pub const TRAINER_BACKGROUNDS: &[TrainerChoice] = &[
    TrainerChoice::with_rule_text(
        "At Least He’s Pretty",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Charm, Novice Command or Intuition.\nRank Down: Combat, Intimidate, and Perception.",
    ),
    TrainerChoice::with_rule_text(
        "Book Worm",
        "Sample Backgrounds · p. 14",
        "Rank Up: One Education Skill at Adept, one at Novice\nRank Down: Athletics, Acrobatics, and Combat.",
    ),
    TrainerChoice::with_rule_text(
        "Hermit",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Education Skill, Novice Perception\nRank Down: Charm, Guile, and Intuition",
    ),
    TrainerChoice::with_rule_text(
        "Fitness Training",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Athletics, Novice Acrobatics\nRank Down: Guile, Intuition, Focus",
    ),
    TrainerChoice::with_rule_text(
        "Old Timer",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Focus, Novice Intuition or Perception,\nRank Down: Acrobatics, Combat, Tech Education",
    ),
    TrainerChoice::with_rule_text(
        "Quick and Small",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Acrobatics, Novice Guile\nRank Down: Athletics, Intimidate, Command",
    ),
    TrainerChoice::with_rule_text(
        "Rough",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Combat, Novice Intimidate\nRank Down: Charm, Guile, Perception",
    ),
    TrainerChoice::with_rule_text(
        "Silver Tongued",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Guile, Novice Charm or Intimidate\nRank Down: Athletics, Combat, Survival",
    ),
    TrainerChoice::with_rule_text(
        "Street Rattata",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Guile, Novice Perception or Stealth\nRank Down: Focus, General Education, Survival",
    ),
    TrainerChoice::with_rule_text(
        "Super Nerd",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Tech Education, Novice Guile\nRank Down: Charm, Intimidate, Intuition",
    ),
    TrainerChoice::with_rule_text(
        "Wild Child",
        "Sample Backgrounds · p. 14",
        "Rank Up: Adept Survival, Novice Athletics or Stealth\nRank Down: General, Tech, and Medicine Education",
    ),
];

/// Every trainer class in the core-book list on pages 67–72, grouped by the
/// rulebook's own categories.
pub const TRAINER_CLASSES: &[TrainerChoice] = &[
    TrainerChoice::new("Ace Trainer", "Introductory Classes · p. 73"),
    TrainerChoice::new("Capture Specialist", "Introductory Classes · p. 73"),
    TrainerChoice::new("Commander", "Introductory Classes · p. 73"),
    TrainerChoice::new("Coordinator", "Introductory Classes · p. 73"),
    TrainerChoice::new("Hobbyist", "Introductory Classes · p. 73"),
    TrainerChoice::new("Mentor", "Introductory Classes · p. 73"),
    TrainerChoice::new("Cheerleader", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Duelist", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Enduring Soul", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Juggler", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Rider", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Taskmaster", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Trickster", "Battling Style Classes · p. 90"),
    TrainerChoice::new("Stat Ace", "Specialist Team Classes · p. 110"),
    TrainerChoice::new("Style Expert", "Specialist Team Classes · p. 110"),
    TrainerChoice::new("Type Ace", "Specialist Team Classes · p. 110"),
    TrainerChoice::new("Chef", "Professional Classes · p. 129"),
    TrainerChoice::new("Chronicler", "Professional Classes · p. 129"),
    TrainerChoice::new("Fashionista", "Professional Classes · p. 129"),
    TrainerChoice::new("Researcher", "Professional Classes · p. 129"),
    TrainerChoice::new("Survivalist", "Professional Classes · p. 129"),
    TrainerChoice::new("Athlete", "Fighter Classes · p. 152"),
    TrainerChoice::new("Dancer", "Fighter Classes · p. 152"),
    TrainerChoice::new("Hunter", "Fighter Classes · p. 152"),
    TrainerChoice::new("Martial Artist", "Fighter Classes · p. 152"),
    TrainerChoice::new("Musician", "Fighter Classes · p. 152"),
    TrainerChoice::new("Provocateur", "Fighter Classes · p. 152"),
    TrainerChoice::new("Rogue", "Fighter Classes · p. 152"),
    TrainerChoice::new("Roughneck", "Fighter Classes · p. 152"),
    TrainerChoice::new("Tumbler", "Fighter Classes · p. 152"),
    TrainerChoice::new("Aura Guardian", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Channeler", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Hex Maniac", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Ninja", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Oracle", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Sage", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Telekinetic", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Telepath", "Supernatural Classes · p. 174"),
    TrainerChoice::new("Warper", "Supernatural Classes · p. 174"),
];

/// All sixty-one edges on rulebook pages 52–56.
pub const TRAINER_EDGES: &[TrainerChoice] = &[
    TrainerChoice::new("Basic Skills", "Skill Edges · p. 52"),
    TrainerChoice::new("Adept Skills", "Skill Edges · p. 52"),
    TrainerChoice::new("Expert Skills", "Skill Edges · p. 52"),
    TrainerChoice::new("Master Skills", "Skill Edges · p. 52"),
    TrainerChoice::new("Skill Stunt", "Skill Edges · p. 52"),
    TrainerChoice::new("Categoric Inclination", "Skill Edges · p. 52"),
    TrainerChoice::new("Skill Enhancement", "Skill Edges · p. 52"),
    TrainerChoice::new("Virtuoso", "Skill Edges · p. 52"),
    TrainerChoice::new("Apricorn Balls", "Crafting Edges · p. 53"),
    TrainerChoice::new("Basic Balls", "Crafting Edges · p. 53"),
    TrainerChoice::new("Basic Cooking", "Crafting Edges · p. 53"),
    TrainerChoice::new("Gem Lore", "Crafting Edges · p. 53"),
    TrainerChoice::new("Green Thumb", "Crafting Edges · p. 53"),
    TrainerChoice::new("Poké Ball Repair", "Crafting Edges · p. 53"),
    TrainerChoice::new("Repel Crafter", "Crafting Edges · p. 53"),
    TrainerChoice::new("Tag Scribe", "Crafting Edges · p. 53"),
    TrainerChoice::new("Beast Master", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Breeder", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Grace", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Groomer", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Paleontologist", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Train the Reserves", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Trainer of Champions", "Pokémon Training Edges · pp. 53–54"),
    TrainerChoice::new("Athletic Initiative", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Bad Mood", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Basic Martial Arts", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Basic Psionics", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Charmer", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Confidence Artist", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Demoralize", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Dynamism", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Expert Manipulator", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Expert Trickster", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Flustering Charisma", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Intimidating Presence", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Kip Up", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Leader", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Nimble Movement", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Slippery", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Smooth", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Sneak’s Tricks", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Stamina", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Survival Drive", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Throwing Masteries", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Weapon of Choice", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Work Up", "Combat Edges · pp. 54–55"),
    TrainerChoice::new("Acrobat", "Other Edges · p. 56"),
    TrainerChoice::new("Art of Stealth", "Other Edges · p. 56"),
    TrainerChoice::new("Elemental Connection", "Other Edges · p. 56"),
    TrainerChoice::new("Instinctive Aptitude", "Other Edges · p. 56"),
    TrainerChoice::new("Instruction", "Other Edges · p. 56"),
    TrainerChoice::new("Iron Mind", "Other Edges · p. 56"),
    TrainerChoice::new("Medic Training", "Other Edges · p. 56"),
    TrainerChoice::new("Mounted Prowess", "Other Edges · p. 56"),
    TrainerChoice::new("Mystic Senses", "Other Edges · p. 56"),
    TrainerChoice::new("PokéPsychologist", "Other Edges · p. 56"),
    TrainerChoice::new("Power Boost", "Other Edges · p. 56"),
    TrainerChoice::new("Scholar", "Other Edges · p. 56"),
    TrainerChoice::new("Swimmer", "Other Edges · p. 56"),
    TrainerChoice::new("Traveler", "Other Edges · p. 56"),
    TrainerChoice::new("Wallrunner", "Other Edges · p. 56"),
];

/// General features and orders available outside trainer classes on pages
/// 59–64. Class features remain custom text because their valid choices depend
/// on the selected class and specialization.
pub const TRAINER_GENERAL_FEATURES: &[TrainerChoice] = &[
    TrainerChoice::new(
        "Command Versatility",
        "Pokémon Raising and Battling · p. 59",
    ),
    TrainerChoice::new("Press", "Pokémon Raising and Battling · p. 59"),
    TrainerChoice::new("Quick Switch", "Pokémon Raising and Battling · p. 59"),
    TrainerChoice::new("Species Savant", "Pokémon Raising and Battling · p. 59"),
    TrainerChoice::new("Tutoring", "Pokémon Raising and Battling · p. 59"),
    TrainerChoice::new("Commander’s Voice", "Training and Order Features · p. 60"),
    TrainerChoice::new("Focused Command", "Training and Order Features · p. 60"),
    TrainerChoice::new("Agility Training", "Training and Order Features · p. 60"),
    TrainerChoice::new("Brutal Training", "Training and Order Features · p. 60"),
    TrainerChoice::new("Focused Training", "Training and Order Features · p. 60"),
    TrainerChoice::new("Inspired Training", "Training and Order Features · p. 60"),
    TrainerChoice::new("Ravager Orders", "Ravager Orders · p. 61"),
    TrainerChoice::new("Reckless Advance", "Ravager Orders · p. 61"),
    TrainerChoice::new("Strike Again!", "Ravager Orders · p. 61"),
    TrainerChoice::new("Marksman Orders", "Marksman Orders · p. 61"),
    TrainerChoice::new("Trick Shot", "Marksman Orders · p. 61"),
    TrainerChoice::new("Long Shot", "Marksman Orders · p. 61"),
    TrainerChoice::new("Trickster Orders", "Trickster Orders · p. 62"),
    TrainerChoice::new("Capricious Whirl", "Trickster Orders · p. 62"),
    TrainerChoice::new("Dazzling Dervish", "Trickster Orders · p. 62"),
    TrainerChoice::new("Guardian Orders", "Guardian Orders · p. 62"),
    TrainerChoice::new("Brace for Impact", "Guardian Orders · p. 62"),
    TrainerChoice::new("Sentinel Stance", "Guardian Orders · p. 62"),
    TrainerChoice::new("Precision Orders", "Precision Orders · p. 62"),
    TrainerChoice::new("Pinpoint Strike", "Precision Orders · p. 62"),
    TrainerChoice::new("Perfect Aim", "Precision Orders · p. 62"),
    TrainerChoice::new("Blur", "Combat Features · p. 63"),
    TrainerChoice::new("Defender", "Combat Features · p. 63"),
    TrainerChoice::new("Dive", "Combat Features · p. 63"),
    TrainerChoice::new("Fighter’s Versatility", "Combat Features · p. 63"),
    TrainerChoice::new("Multi-Tasking", "Combat Features · p. 63"),
    TrainerChoice::new("Signature Move", "Combat Features · p. 63"),
    TrainerChoice::new("Type Expertise", "Combat Features · p. 63"),
    TrainerChoice::new("Walk It Off", "Combat Features · p. 63"),
    TrainerChoice::new("First Aid Expertise", "Other Features · p. 64"),
    TrainerChoice::new("Let Me Help You With That", "Other Features · p. 64"),
    TrainerChoice::new("Poké Ball Crafter", "Other Features · p. 64"),
    TrainerChoice::new("PokéManiac", "Other Features · p. 64"),
    TrainerChoice::new("Psionic Sight", "Other Features · p. 64"),
    TrainerChoice::new("Skill Monkey", "Other Features · p. 64"),
];

/// The six combat stats to which the one stat point gained each trainer level
/// can be assigned (Character Advancement, rulebook page 19). The persisted
/// value remains text so legacy notation and exceptional GM awards still work.
pub const TRAINER_STAT_POINTS: &[TrainerChoice] = &[
    TrainerChoice::new("+1 HP", "Level Stat Point · p. 19"),
    TrainerChoice::new("+1 Atk", "Level Stat Point · p. 19"),
    TrainerChoice::new("+1 Def", "Level Stat Point · p. 19"),
    TrainerChoice::new("+1 SpAtk", "Level Stat Point · p. 19"),
    TrainerChoice::new("+1 SpDef", "Level Stat Point · p. 19"),
    TrainerChoice::new("+1 Speed", "Level Stat Point · p. 19"),
];

/// Stat Ace's five combat-stat specializations (page 112). HP is deliberately
/// absent because the class chooses among these five stats, not all six.
pub const STAT_ACE_SPECIALIZATIONS: &[TrainerChoice] = &[
    TrainerChoice::new("Attack", "Stat Ace Specialization · p. 112"),
    TrainerChoice::new("Defense", "Stat Ace Specialization · p. 112"),
    TrainerChoice::new("Special Attack", "Stat Ace Specialization · p. 112"),
    TrainerChoice::new("Special Defense", "Stat Ace Specialization · p. 112"),
    TrainerChoice::new("Speed", "Stat Ace Specialization · p. 112"),
];

/// Style Expert's five Contest-stat specializations (page 115).
pub const STYLE_EXPERT_SPECIALIZATIONS: &[TrainerChoice] = &[
    TrainerChoice::new("Beauty", "Style Expert Specialization · p. 115"),
    TrainerChoice::new("Cool", "Style Expert Specialization · p. 115"),
    TrainerChoice::new("Cute", "Style Expert Specialization · p. 115"),
    TrainerChoice::new("Smart", "Style Expert Specialization · p. 115"),
    TrainerChoice::new("Tough", "Style Expert Specialization · p. 115"),
];

/// The eighteen Type Ace specializations on pages 119–128.
pub const TYPE_ACE_SPECIALIZATIONS: &[TrainerChoice] = &[
    TrainerChoice::new("Bug", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Dark", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Dragon", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Electric", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Fairy", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Fighting", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Fire", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Flying", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Ghost", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Grass", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Ground", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Ice", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Normal", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Poison", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Psychic", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Rock", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Steel", "Type Ace Specialization · pp. 119–128"),
    TrainerChoice::new("Water", "Type Ace Specialization · pp. 119–128"),
];

/// Researcher Fields of Study from the detailed headings on pages 140–147.
/// The page-129 summary uses two different labels (`General Knowledge` and
/// `Crystal Artifice`); these choices intentionally follow the detailed
/// headings rather than silently inventing a normalized name. Custom mode
/// remains available for either source wording and for recording two fields.
pub const RESEARCHER_FIELDS_OF_STUDY: &[TrainerChoice] = &[
    TrainerChoice::new(
        "General Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Apothecary Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Artificer Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Botany Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Chemistry Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Climatology Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Occultism Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Paleontology Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
    TrainerChoice::new(
        "Pokémon Caretaking Research Field",
        "Researcher Field of Study · pp. 140–147",
    ),
];

/// Survivalist terrains from page 149. The same page permits analogous
/// terrains with GM approval, so the editor also offers custom mode.
pub const SURVIVALIST_TERRAINS: &[TrainerChoice] = &[
    TrainerChoice::new("Grassland", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Forest", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Wetlands", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Ocean", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Tundra", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Mountain", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Cave", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Urban", "Survivalist Terrain · p. 149"),
    TrainerChoice::new("Desert", "Survivalist Terrain · p. 149"),
];

/// Martial Artist fighting-style specializations from pages 160–161.
pub const MARTIAL_ARTIST_SPECIALIZATIONS: &[TrainerChoice] = &[
    TrainerChoice::new("Guts", "Martial Artist Specialization · pp. 160–161"),
    TrainerChoice::new("Inner Focus", "Martial Artist Specialization · pp. 160–161"),
    TrainerChoice::new("Iron Fist", "Martial Artist Specialization · pp. 160–161"),
    TrainerChoice::new("Limber", "Martial Artist Specialization · pp. 160–161"),
    TrainerChoice::new("Reckless", "Martial Artist Specialization · pp. 160–161"),
    TrainerChoice::new("Technician", "Martial Artist Specialization · pp. 160–161"),
];

/// Return the explicit specialization choices for a core class, or an empty
/// slice when the class has no fixed core-book selector.
pub fn trainer_class_specializations(class_name: &str) -> &'static [TrainerChoice] {
    match class_name {
        "Stat Ace" => STAT_ACE_SPECIALIZATIONS,
        "Style Expert" => STYLE_EXPERT_SPECIALIZATIONS,
        "Type Ace" => TYPE_ACE_SPECIALIZATIONS,
        "Researcher" => RESEARCHER_FIELDS_OF_STUDY,
        "Survivalist" => SURVIVALIST_TERRAINS,
        "Martial Artist" => MARTIAL_ARTIST_SPECIALIZATIONS,
        _ => &[],
    }
}

/// Find a named choice in one or more choice slices.
pub fn find_trainer_choice<'a>(
    groups: &[&'a [TrainerChoice]],
    name: &str,
) -> Option<&'a TrainerChoice> {
    groups
        .iter()
        .flat_map(|group| group.iter())
        .find(|choice| choice.name == name)
}

/// Return the exact sample-background rules for a canonical background name.
pub fn trainer_background_rule_text(name: &str) -> Option<&'static str> {
    TRAINER_BACKGROUNDS
        .iter()
        .find(|choice| choice.name == name)
        .map(|choice| choice.rule_text)
}
