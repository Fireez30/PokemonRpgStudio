//! Markdown export for trainer sheets.
//!
//! Produces a document shaped like the group's reference sheet
//! (`to_develop/trainer_sheet.md`): identity, built-in and custom skills,
//! derived capabilities, combat stats, equipment, edges/features/abilities,
//! classes, items, progression, and notes. Derived values honor the record's
//! manual overrides through [`TrainerRules`].

use crate::models::{
    BODY_SKILLS, COMBAT_STATS, MIND_SKILLS, NamedBuff, SPIRIT_SKILLS, TrainerItem, TrainerRecord,
};
use crate::rules::TrainerRules;
use std::fmt::Write as _;

/// Produces the Markdown version of a trainer sheet.
#[derive(Clone, Copy, Debug, Default)]
pub struct TrainerExporter;

impl TrainerExporter {
    /// Render a trainer sheet as a Markdown document.
    pub fn to_markdown(record: &TrainerRecord) -> String {
        let mut out = String::new();
        let name = record.display_name();

        let _ = writeln!(out, "# Fiche {name}");
        let _ = writeln!(out);
        let _ = writeln!(out, "Name: {}", record.name);
        let _ = writeln!(out);
        let _ = writeln!(out, "Gender: {}", record.gender);
        let _ = writeln!(out);
        let _ = writeln!(out, "Age: {}", record.age);
        let _ = writeln!(out);
        let _ = writeln!(out, "Background: {}", record.background);
        let _ = writeln!(out);
        if !record.background_buffs.trim().is_empty() {
            let _ = writeln!(out, "Background buffs: {}", record.background_buffs);
            let _ = writeln!(out);
        }
        let _ = writeln!(
            out,
            "Height / Weight: {} , {}",
            record.height, record.weight
        );
        let _ = writeln!(out);
        if !record.description.trim().is_empty() {
            let _ = writeln!(out, "Description: {}", record.description);
            let _ = writeln!(out);
        }
        let _ = writeln!(out, "PokeDolls: {}", record.pokedolls);
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Pokemon Shiny Roll: **{}**/ 100",
            record.pokemon_shiny_roll
        );
        let _ = writeln!(out);
        if !record.card_rolls.is_empty() {
            let rolls = record
                .card_rolls
                .iter()
                .map(|roll| format!("**{roll}**/100"))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(out, "Card roll: {rolls}");
            let _ = writeln!(out);
        }
        if !record.card_shiny_rolls.is_empty() {
            let rolls = record
                .card_shiny_rolls
                .iter()
                .map(|roll| format!("**{roll}**/100"))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(out, "Card shiny roll: {rolls}");
            let _ = writeln!(out);
        }

        write_skill_table(&mut out, "Body", &BODY_SKILLS, record);
        write_skill_table(&mut out, "Mind", &MIND_SKILLS, record);
        write_skill_table(&mut out, "Spirit", &SPIRIT_SKILLS, record);
        write_custom_skill_table(&mut out, record);

        let _ = writeln!(
            out,
            "Level : {} EXP: {} / {} Injuries : {}",
            format_level(record.level),
            record.experience,
            record.experience_max,
            record.injuries
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Phy Evade : {}, Spec Evade : {}, Spd Evade : {}",
            TrainerRules::effective_phy_evade(record),
            TrainerRules::effective_spec_evade(record),
            TrainerRules::effective_spd_evade(record)
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Overland : {}, Swim : {}, Power : {}",
            format_number(TrainerRules::effective_overland(record)),
            format_number(TrainerRules::effective_swim(record)),
            TrainerRules::effective_power(record)
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Throwing Range : {} , Jump L/H : {}/{}",
            TrainerRules::effective_throwing_range(record),
            format_number(TrainerRules::effective_jump_long(record)),
            format_number(TrainerRules::effective_jump_high(record))
        );
        let _ = writeln!(out);
        let _ = writeln!(out, "*Overland = 3 + [(Athl+Acro)/2] Swim = Overland/2*");
        let _ = writeln!(out);
        let _ = writeln!(out, "*Throwing Range = 4 + Athl*");
        let _ = writeln!(out);

        write_current_stats(&mut out, record);
        write_initial_stats(&mut out, record);
        write_equipment(&mut out, record);
        write_name_list(&mut out, "Initial Edges", &record.initial_edges);
        write_name_list(&mut out, "Initial Features", &record.initial_features);
        write_named_buff_table(&mut out, "Final Edges", &record.final_edges);
        write_named_buff_table(&mut out, "Final Feature List", &record.final_features);
        write_named_buff_table(&mut out, "Final Abilities List", &record.abilities);
        write_classes(&mut out, record);
        write_items(&mut out, &record.items);
        write_progression(&mut out, record);

        if !record.notes.trim().is_empty() {
            let _ = writeln!(out, "**Notes :**");
            let _ = writeln!(out);
            let _ = writeln!(out, "{}", record.notes.trim());
            let _ = writeln!(out);
        }

        out
    }
}

/// Format a level, dropping a trailing `.0` for whole levels.
fn format_level(level: f64) -> String {
    format_number(level)
}

/// Format a number without a trailing `.0` when it is whole.
fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn write_skill_table(out: &mut String, title: &str, skills: &[&str], record: &TrainerRecord) {
    let _ = writeln!(out, "**{title}**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| | **initial roll** | **current roll** |");
    let _ = writeln!(out, "| --- | --- | --- |");
    for skill in skills {
        let initial = record.initial_skill(skill);
        let current = record.skill(skill);
        let _ = writeln!(
            out,
            "| {skill} | {} | {} |",
            initial.dice_text(),
            current.dice_text()
        );
    }
    let _ = writeln!(out);
}

fn write_custom_skill_table(out: &mut String, record: &TrainerRecord) {
    if !record
        .custom_skills
        .iter()
        .any(|skill| !skill.name.trim().is_empty())
    {
        return;
    }
    let _ = writeln!(out, "**Custom Skills**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| | **initial roll** | **current roll** |");
    let _ = writeln!(out, "| --- | --- | --- |");
    for skill in record
        .custom_skills
        .iter()
        .filter(|skill| !skill.name.trim().is_empty())
    {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            skill.name,
            skill.initial.dice_text(),
            skill.current.dice_text()
        );
    }
    let _ = writeln!(out);
}

fn write_current_stats(out: &mut String, record: &TrainerRecord) {
    let _ = writeln!(out, "**Current Stats**");
    let _ = writeln!(out);
    let hp = TrainerRules::hp_status(record);
    let _ = writeln!(
        out,
        "| Hit Points Max : {} | Hit Points: {}/{} |",
        hp.base_max_hp, hp.current_hp, hp.max_hp
    );
    let _ = writeln!(out, "| --- | --- |");
    if hp.injury_reduction() > 0 {
        let _ = writeln!(
            out,
            "*Max HP after {} injuries: {} (reduced by {})*",
            hp.injuries,
            hp.max_hp,
            hp.injury_reduction()
        );
        let _ = writeln!(out);
    }
    let ap_current = record.ap_current.unwrap_or(record.ap_max);
    let _ = writeln!(
        out,
        "| Actions Points Max : {} | Actions Points : {}/{} |",
        record.ap_max, ap_current, record.ap_max
    );
    for stat in COMBAT_STATS {
        let value = record.stat(stat);
        let effective_max = value.effective_max();
        let mut modifiers = String::new();
        if value.bonus != 0 {
            let _ = write!(modifiers, " {:+} bonus", value.bonus);
        }
        if !value.note.trim().is_empty() {
            let _ = write!(modifiers, "  {}", value.note.trim());
        }
        let _ = writeln!(
            out,
            "| Max {stat}: {effective_max}{modifiers} | Current {stat}: {}/{effective_max} |",
            value.current_or_max(),
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "*Trainer Hit Points = Trainer's Level x 2 + (HP x 3) +10; injuries reduce the maximum by 1/10 each*"
    );
    let _ = writeln!(out);
}

fn write_initial_stats(out: &mut String, record: &TrainerRecord) {
    let _ = writeln!(out, "**Initial Stats**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| | **Initial stat** | **Initial buffs** |");
    let _ = writeln!(out, "| --- | --- | --- |");
    for stat in COMBAT_STATS {
        let value = record.initial_stats.get(stat).cloned().unwrap_or_default();
        let buff = if value.buff == 0 {
            String::new()
        } else if value.buff > 0 {
            format!("+{}", value.buff)
        } else {
            format!("{}", value.buff)
        };
        let _ = writeln!(out, "| {stat} | {} | {buff} |", value.value);
    }
    let _ = writeln!(out);
}

fn write_equipment(out: &mut String, record: &TrainerRecord) {
    let equipment = &record.equipment;
    let _ = writeln!(out, "**Equipment**");
    let _ = writeln!(out);
    let _ = writeln!(out, "Head : {}", equipment.head);
    let _ = writeln!(out);
    let _ = writeln!(out, "Body : {}", equipment.body);
    let _ = writeln!(out);
    let _ = writeln!(out, "Main hand : {}", equipment.main_hand);
    let _ = writeln!(out);
    let _ = writeln!(out, "Off hand : {}", equipment.off_hand);
    let _ = writeln!(out);
    let _ = writeln!(out, "Feet : {}", equipment.feet);
    let _ = writeln!(out);
    let _ = writeln!(out, "Accessory : {}", equipment.accessory);
    let _ = writeln!(out);
}

fn write_name_list(out: &mut String, title: &str, names: &[String]) {
    let _ = writeln!(out, "**{title}**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| {title} |");
    let _ = writeln!(out, "| --- |");
    for name in names {
        let _ = writeln!(out, "| {name} |");
    }
    let _ = writeln!(out);
}

fn write_named_buff_table(out: &mut String, title: &str, entries: &[NamedBuff]) {
    let _ = writeln!(out, "**{title}**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| **Name** | **Buff** |");
    let _ = writeln!(out, "| --- | --- |");
    for entry in entries {
        let _ = writeln!(out, "| {} | {} |", entry.name, entry.buff);
    }
    let _ = writeln!(out);
}

fn write_classes(out: &mut String, record: &TrainerRecord) {
    for class in &record.classes {
        let _ = writeln!(out, "**Class : {}**", class.display_name());
        let _ = writeln!(out);
        let _ = writeln!(out, "| **Class feature** | **Buff** |");
        let _ = writeln!(out, "| --- | --- |");
        for feature in &class.features {
            let _ = writeln!(out, "| {} | {} |", feature.name, feature.buff);
        }
        let _ = writeln!(out);
    }
}

fn write_items(out: &mut String, items: &[TrainerItem]) {
    let _ = writeln!(out, "**Item list**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| **Item** | **Effect** | **Quantity** |");
    let _ = writeln!(out, "| --- | --- | --- |");
    for item in items {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            item.name, item.effect, item.quantity
        );
    }
    let _ = writeln!(out);
}

fn write_progression(out: &mut String, record: &TrainerRecord) {
    let _ = writeln!(out, "**Progression**");
    let _ = writeln!(out);
    let _ = writeln!(out, "| | **Edge / Feature** | **Stat points** |");
    let _ = writeln!(out, "| --- | --- | --- |");
    for entry in &record.progression {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            entry.level, entry.edge_feature, entry.stat_points
        );
    }
    let _ = writeln!(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CustomSkill, NamedBuff, SkillValue, TrainerItem};

    #[test]
    fn markdown_contains_the_major_sections() {
        let mut record = TrainerRecord {
            name: "Liam Forgeacier".to_owned(),
            gender: "Male".to_owned(),
            age: 21,
            level: 14.2,
            ..TrainerRecord::default()
        };
        record
            .skills_current
            .insert("Athletics".to_owned(), SkillValue::new(3, 1));
        record.custom_skills.push(CustomSkill {
            name: "Lockpicking".to_owned(),
            initial: SkillValue::new(2, 0),
            current: SkillValue::new(4, 1),
        });
        record
            .final_edges
            .push(NamedBuff::new("Acrobat", "(Jump H/L +1)"));
        record.items.push(TrainerItem {
            name: "Potion".to_owned(),
            effect: "Heal 20 HP".to_owned(),
            quantity: 26,
        });
        record.normalize();

        let markdown = TrainerExporter::to_markdown(&record);
        assert!(markdown.contains("# Fiche Liam Forgeacier"));
        assert!(markdown.contains("**Body**"));
        assert!(markdown.contains("**Mind**"));
        assert!(markdown.contains("**Spirit**"));
        assert!(markdown.contains("| Athletics | 2d6 | 3d6(+1) |"));
        assert!(markdown.contains("**Custom Skills**"));
        assert!(markdown.contains("| Lockpicking | 2d6 | 4d6(+1) |"));
        assert!(markdown.contains("**Current Stats**"));
        assert!(markdown.contains("**Equipment**"));
        assert!(markdown.contains("**Final Edges**"));
        assert!(markdown.contains("| Acrobat | (Jump H/L +1) |"));
        assert!(markdown.contains("**Item list**"));
        assert!(markdown.contains("| Potion | Heal 20 HP | 26 |"));
        assert!(markdown.contains("Level : 14.2"));
    }

    #[test]
    fn whole_levels_and_numbers_drop_the_decimal() {
        assert_eq!(format_number(6.0), "6");
        assert_eq!(format_number(6.5), "6.5");
        assert_eq!(format_level(14.0), "14");
        assert_eq!(format_level(14.2), "14.2");
    }
}
