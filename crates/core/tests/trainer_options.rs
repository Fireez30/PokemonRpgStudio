//! Verification of the predefined trainer-sheet choices against PTU 1.05.

use pokemon_rpg_studio_core::rules::{
    MARTIAL_ARTIST_SPECIALIZATIONS, RESEARCHER_FIELDS_OF_STUDY, STAT_ACE_SPECIALIZATIONS,
    STYLE_EXPERT_SPECIALIZATIONS, SURVIVALIST_TERRAINS, TRAINER_BACKGROUNDS, TRAINER_CLASSES,
    TRAINER_EDGES, TRAINER_GENERAL_FEATURES, TRAINER_STAT_POINTS, TYPE_ACE_SPECIALIZATIONS,
    TrainerChoice, find_trainer_choice, trainer_background_rule_text,
    trainer_class_specializations,
};
use std::collections::BTreeSet;

fn names(choices: &[TrainerChoice]) -> Vec<&str> {
    choices.iter().map(|choice| choice.name).collect()
}

fn assert_unique(choices: &[TrainerChoice]) {
    let unique = choices
        .iter()
        .map(|choice| choice.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), choices.len(), "duplicate trainer choices");
}

#[test]
fn sample_backgrounds_and_rule_text_match_page_fourteen() {
    let expected = [
        (
            "At Least He’s Pretty",
            "Rank Up: Adept Charm, Novice Command or Intuition.\nRank Down: Combat, Intimidate, and Perception.",
        ),
        (
            "Book Worm",
            "Rank Up: One Education Skill at Adept, one at Novice\nRank Down: Athletics, Acrobatics, and Combat.",
        ),
        (
            "Hermit",
            "Rank Up: Adept Education Skill, Novice Perception\nRank Down: Charm, Guile, and Intuition",
        ),
        (
            "Fitness Training",
            "Rank Up: Adept Athletics, Novice Acrobatics\nRank Down: Guile, Intuition, Focus",
        ),
        (
            "Old Timer",
            "Rank Up: Adept Focus, Novice Intuition or Perception,\nRank Down: Acrobatics, Combat, Tech Education",
        ),
        (
            "Quick and Small",
            "Rank Up: Adept Acrobatics, Novice Guile\nRank Down: Athletics, Intimidate, Command",
        ),
        (
            "Rough",
            "Rank Up: Adept Combat, Novice Intimidate\nRank Down: Charm, Guile, Perception",
        ),
        (
            "Silver Tongued",
            "Rank Up: Adept Guile, Novice Charm or Intimidate\nRank Down: Athletics, Combat, Survival",
        ),
        (
            "Street Rattata",
            "Rank Up: Adept Guile, Novice Perception or Stealth\nRank Down: Focus, General Education, Survival",
        ),
        (
            "Super Nerd",
            "Rank Up: Adept Tech Education, Novice Guile\nRank Down: Charm, Intimidate, Intuition",
        ),
        (
            "Wild Child",
            "Rank Up: Adept Survival, Novice Athletics or Stealth\nRank Down: General, Tech, and Medicine Education",
        ),
    ];
    let actual = TRAINER_BACKGROUNDS
        .iter()
        .map(|choice| (choice.name, choice.rule_text))
        .collect::<Vec<_>>();
    assert_eq!(actual.as_slice(), expected.as_slice());
    assert_unique(TRAINER_BACKGROUNDS);
    assert_eq!(
        trainer_background_rule_text("Wild Child"),
        Some(expected[10].1)
    );
    assert_eq!(trainer_background_rule_text("wild child"), None);
    assert_eq!(trainer_background_rule_text("GM Approved Background"), None);
}

#[test]
fn trainer_classes_match_the_complete_core_book_roster() {
    let expected = [
        "Ace Trainer",
        "Capture Specialist",
        "Commander",
        "Coordinator",
        "Hobbyist",
        "Mentor",
        "Cheerleader",
        "Duelist",
        "Enduring Soul",
        "Juggler",
        "Rider",
        "Taskmaster",
        "Trickster",
        "Stat Ace",
        "Style Expert",
        "Type Ace",
        "Chef",
        "Chronicler",
        "Fashionista",
        "Researcher",
        "Survivalist",
        "Athlete",
        "Dancer",
        "Hunter",
        "Martial Artist",
        "Musician",
        "Provocateur",
        "Rogue",
        "Roughneck",
        "Tumbler",
        "Aura Guardian",
        "Channeler",
        "Hex Maniac",
        "Ninja",
        "Oracle",
        "Sage",
        "Telekinetic",
        "Telepath",
        "Warper",
    ];
    assert_eq!(names(TRAINER_CLASSES), expected.to_vec());
    assert_unique(TRAINER_CLASSES);
}

#[test]
fn edges_match_pages_fifty_two_through_fifty_six() {
    let expected = [
        "Basic Skills",
        "Adept Skills",
        "Expert Skills",
        "Master Skills",
        "Skill Stunt",
        "Categoric Inclination",
        "Skill Enhancement",
        "Virtuoso",
        "Apricorn Balls",
        "Basic Balls",
        "Basic Cooking",
        "Gem Lore",
        "Green Thumb",
        "Poké Ball Repair",
        "Repel Crafter",
        "Tag Scribe",
        "Beast Master",
        "Breeder",
        "Grace",
        "Groomer",
        "Paleontologist",
        "Train the Reserves",
        "Trainer of Champions",
        "Athletic Initiative",
        "Bad Mood",
        "Basic Martial Arts",
        "Basic Psionics",
        "Charmer",
        "Confidence Artist",
        "Demoralize",
        "Dynamism",
        "Expert Manipulator",
        "Expert Trickster",
        "Flustering Charisma",
        "Intimidating Presence",
        "Kip Up",
        "Leader",
        "Nimble Movement",
        "Slippery",
        "Smooth",
        "Sneak’s Tricks",
        "Stamina",
        "Survival Drive",
        "Throwing Masteries",
        "Weapon of Choice",
        "Work Up",
        "Acrobat",
        "Art of Stealth",
        "Elemental Connection",
        "Instinctive Aptitude",
        "Instruction",
        "Iron Mind",
        "Medic Training",
        "Mounted Prowess",
        "Mystic Senses",
        "PokéPsychologist",
        "Power Boost",
        "Scholar",
        "Swimmer",
        "Traveler",
        "Wallrunner",
    ];
    assert_eq!(names(TRAINER_EDGES), expected.to_vec());
    assert_unique(TRAINER_EDGES);
}

#[test]
fn general_features_and_orders_match_pages_fifty_nine_through_sixty_four() {
    let expected = [
        "Command Versatility",
        "Press",
        "Quick Switch",
        "Species Savant",
        "Tutoring",
        "Commander’s Voice",
        "Focused Command",
        "Agility Training",
        "Brutal Training",
        "Focused Training",
        "Inspired Training",
        "Ravager Orders",
        "Reckless Advance",
        "Strike Again!",
        "Marksman Orders",
        "Trick Shot",
        "Long Shot",
        "Trickster Orders",
        "Capricious Whirl",
        "Dazzling Dervish",
        "Guardian Orders",
        "Brace for Impact",
        "Sentinel Stance",
        "Precision Orders",
        "Pinpoint Strike",
        "Perfect Aim",
        "Blur",
        "Defender",
        "Dive",
        "Fighter’s Versatility",
        "Multi-Tasking",
        "Signature Move",
        "Type Expertise",
        "Walk It Off",
        "First Aid Expertise",
        "Let Me Help You With That",
        "Poké Ball Crafter",
        "PokéManiac",
        "Psionic Sight",
        "Skill Monkey",
    ];
    assert_eq!(names(TRAINER_GENERAL_FEATURES), expected.to_vec());
    assert_unique(TRAINER_GENERAL_FEATURES);
}

#[test]
fn stat_point_choices_cover_the_six_combat_stats() {
    let expected = [
        "+1 HP", "+1 Atk", "+1 Def", "+1 SpAtk", "+1 SpDef", "+1 Speed",
    ];
    assert_eq!(names(TRAINER_STAT_POINTS), expected.to_vec());
    assert_unique(TRAINER_STAT_POINTS);
}

#[test]
fn class_specializations_match_their_explicit_rulebook_selectors() {
    fn expect(choices: &[TrainerChoice], expected: &[&str]) {
        assert_eq!(names(choices), expected.to_vec());
        assert_unique(choices);
    }

    expect(
        STAT_ACE_SPECIALIZATIONS,
        &[
            "Attack",
            "Defense",
            "Special Attack",
            "Special Defense",
            "Speed",
        ],
    );
    expect(
        STYLE_EXPERT_SPECIALIZATIONS,
        &["Beauty", "Cool", "Cute", "Smart", "Tough"],
    );
    expect(
        TYPE_ACE_SPECIALIZATIONS,
        &[
            "Bug", "Dark", "Dragon", "Electric", "Fairy", "Fighting", "Fire", "Flying", "Ghost",
            "Grass", "Ground", "Ice", "Normal", "Poison", "Psychic", "Rock", "Steel", "Water",
        ],
    );
    expect(
        RESEARCHER_FIELDS_OF_STUDY,
        &[
            "General Research Field",
            "Apothecary Research Field",
            "Artificer Research Field",
            "Botany Research Field",
            "Chemistry Research Field",
            "Climatology Research Field",
            "Occultism Research Field",
            "Paleontology Research Field",
            "Pokémon Caretaking Research Field",
        ],
    );
    expect(
        SURVIVALIST_TERRAINS,
        &[
            "Grassland",
            "Forest",
            "Wetlands",
            "Ocean",
            "Tundra",
            "Mountain",
            "Cave",
            "Urban",
            "Desert",
        ],
    );
    expect(
        MARTIAL_ARTIST_SPECIALIZATIONS,
        &[
            "Guts",
            "Inner Focus",
            "Iron Fist",
            "Limber",
            "Reckless",
            "Technician",
        ],
    );

    assert_eq!(
        trainer_class_specializations("Stat Ace"),
        STAT_ACE_SPECIALIZATIONS
    );
    assert_eq!(
        trainer_class_specializations("Style Expert"),
        STYLE_EXPERT_SPECIALIZATIONS
    );
    assert_eq!(
        trainer_class_specializations("Type Ace"),
        TYPE_ACE_SPECIALIZATIONS
    );
    assert_eq!(
        trainer_class_specializations("Researcher"),
        RESEARCHER_FIELDS_OF_STUDY
    );
    assert_eq!(
        trainer_class_specializations("Survivalist"),
        SURVIVALIST_TERRAINS
    );
    assert_eq!(
        trainer_class_specializations("Martial Artist"),
        MARTIAL_ARTIST_SPECIALIZATIONS
    );
    assert!(trainer_class_specializations("Ace Trainer").is_empty());
    assert!(trainer_class_specializations("ACE Ghost").is_empty());
}

#[test]
fn choice_lookup_supports_combined_pickers_without_aliasing_custom_text() {
    let groups = [TRAINER_EDGES, TRAINER_GENERAL_FEATURES, TRAINER_CLASSES];
    assert_eq!(
        find_trainer_choice(&groups, "Acrobat").map(|choice| choice.name),
        Some("Acrobat")
    );
    assert_eq!(
        find_trainer_choice(&groups, "Agility Training").map(|choice| choice.name),
        Some("Agility Training")
    );
    assert_eq!(
        find_trainer_choice(&groups, "Ace Trainer").map(|choice| choice.name),
        Some("Ace Trainer")
    );
    assert!(find_trainer_choice(&groups, "Basic Skill Intuition").is_none());
    assert!(find_trainer_choice(&groups, "ACE Ghost").is_none());
    assert!(find_trainer_choice(&groups, "acrobat").is_none());
}
