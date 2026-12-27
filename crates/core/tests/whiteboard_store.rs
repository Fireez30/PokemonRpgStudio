use pokemon_rpg_studio_core::models::{
    BoardCell, BoardItem, BoardItemKind, BoardPoint, BoardRect, Whiteboard,
};
use pokemon_rpg_studio_core::storage::WhiteboardStore;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn stroke(points: &[(f64, f64)]) -> BoardItem {
    BoardItem {
        kind: BoardItemKind::Stroke,
        thickness: 4.0,
        points: points
            .iter()
            .map(|(x, y)| BoardPoint::new(*x, *y))
            .collect(),
        ..BoardItem::default()
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[test]
fn stroke_hit_test_follows_the_line() {
    let stroke = stroke(&[(0.0, 0.0), (100.0, 0.0)]);
    assert!(stroke.hit_test(BoardPoint::new(50.0, 3.0), 2.0));
    assert!(!stroke.hit_test(BoardPoint::new(50.0, 10.0), 2.0));
    assert_eq!(stroke.bounds(), BoardRect::new(0.0, 0.0, 100.0, 0.0));
}

#[test]
fn topmost_item_is_hit_first() {
    let mut cell = BoardCell::default();
    let below = BoardItem {
        kind: BoardItemKind::Rectangle,
        width: 100.0,
        height: 100.0,
        ..BoardItem::default()
    };
    let above = BoardItem {
        kind: BoardItemKind::Image,
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
        ..BoardItem::default()
    };
    cell.items.push(below);
    cell.items.push(above);
    assert!(std::ptr::eq(
        cell.hit_test(BoardPoint::new(60.0, 60.0), 0.0).unwrap(),
        &cell.items[1]
    ));
    assert!(std::ptr::eq(
        cell.hit_test(BoardPoint::new(10.0, 10.0), 0.0).unwrap(),
        &cell.items[0]
    ));
    assert!(cell.hit_test(BoardPoint::new(500.0, 500.0), 0.0).is_none());
}

#[test]
fn cells_form_a_grid_without_gaps() {
    let mut board = Whiteboard {
        columns: 3,
        rows: 2,
        cell_size: 100.0,
        ..Whiteboard::default()
    }
    .normalized();
    assert_eq!(board.cells.len(), 6);
    assert_eq!(
        board.cell_rect(4),
        BoardRect::new(100.0, 100.0, 100.0, 100.0)
    );
    assert_eq!(board.extent(), BoardRect::new(0.0, 0.0, 300.0, 200.0));
    assert_eq!(board.cell_at(BoardPoint::new(0.0, 0.0)), 0);
    assert_eq!(board.cell_at(BoardPoint::new(250.0, 150.0)), 5);
    assert_eq!(board.cell_at(BoardPoint::new(-1.0, 50.0)), -1);
    assert_eq!(board.cell_at(BoardPoint::new(300.0, 50.0)), -1);

    board.cells[4].items.push(BoardItem {
        kind: BoardItemKind::Image,
        x: 10.0,
        y: 10.0,
        width: 20.0,
        height: 20.0,
        ..BoardItem::default()
    });
    let (cell, _) = board.hit_test(BoardPoint::new(115.0, 115.0), 0.0).unwrap();
    assert_eq!(cell, 4);
    assert!(board.hit_test(BoardPoint::new(15.0, 15.0), 0.0).is_none());
}

#[test]
fn items_move_between_cells_and_cells_swap() {
    let mut board = Whiteboard {
        columns: 2,
        rows: 1,
        cell_size: 100.0,
        ..Whiteboard::default()
    }
    .normalized();
    board.cells[0].items.push(BoardItem {
        kind: BoardItemKind::Image,
        x: 70.0,
        y: 40.0,
        width: 20.0,
        height: 20.0,
        ..BoardItem::default()
    });
    board.cells[0].items[0].move_by(20.0, 0.0);
    let dragged = board.cells[0].items[0].clone();
    board.move_item_to_cell(&dragged, 1);
    assert!(board.cells[0].items.is_empty());
    assert_eq!(board.cells[1].items.len(), 1);
    assert_eq!(
        board.cells[1].items[0].bounds(),
        BoardRect::new(0.0, 40.0, 20.0, 20.0)
    );

    board.cells[0].items.push(BoardItem {
        kind: BoardItemKind::Text,
        text: Some("A".to_owned()),
        ..BoardItem::default()
    });
    board.swap_cells(0, 1);
    assert_eq!(board.cells[0].items[0].kind, BoardItemKind::Image);
    assert_eq!(board.cells[1].items[0].text.as_deref(), Some("A"));
}

#[test]
fn resizing_the_grid_keeps_cells_in_place() {
    let mut board = Whiteboard {
        columns: 2,
        rows: 2,
        ..Whiteboard::default()
    }
    .normalized();
    board.cells[3].items.push(BoardItem {
        kind: BoardItemKind::Text,
        text: Some("B".to_owned()),
        ..BoardItem::default()
    });
    assert_eq!(board.items_outside(3, 3), 0);
    board.resize(3, 3);
    assert_eq!(board.cells.len(), 9);
    assert_eq!(board.cells[4].items[0].text.as_deref(), Some("B"));
    assert_eq!(board.items_outside(3, 1), 1);
    board.resize(1, 3);
    assert_eq!(board.cells.len(), 3);
    assert_eq!(board.all_items().count(), 0);
}

#[test]
fn old_boards_move_into_the_first_cell() {
    let board = Whiteboard::from_json(
        r#"{"Items":[{"Kind":"Rectangle","X":-100,"Y":-50,"Width":1000,"Height":200}],"ShowGrid":true}"#,
    )
    .unwrap();
    assert_eq!(board.legacy_items, None);
    assert!(board.show_grid);
    assert_eq!(board.cells.len(), 6);
    assert_eq!(board.cells[0].items.len(), 1);
    assert_eq!(
        board.cells[0].items[0].bounds(),
        BoardRect::new(40.0, 40.0, 1000.0, 200.0)
    );
    assert_eq!(board.cell_size, 1080.0);
    let root: Value = serde_json::from_str(&board.to_json().unwrap()).unwrap();
    assert!(root.get("Items").is_none());
    assert!(root.get("Cells").is_some());

    let boxed = Whiteboard::from_json(
        r#"{"Boxes":[{"Title":"Map","Items":[{"Kind":"Text","Text":"A"}]},{},{}],"Columns":2}"#,
    )
    .unwrap();
    assert_eq!(boxed.legacy_boxes, None);
    assert_eq!((boxed.columns, boxed.rows, boxed.cells.len()), (2, 2, 4));
    assert_eq!(boxed.cells[0].items[0].text.as_deref(), Some("A"));
}

#[test]
fn move_and_resize_preserve_reference_geometry() {
    let mut stroke = stroke(&[(0.0, 0.0), (10.0, 20.0)]);
    stroke.move_by(5.0, 5.0);
    assert_eq!(stroke.bounds(), BoardRect::new(5.0, 5.0, 10.0, 20.0));
    let from = stroke.bounds();
    stroke.resize(from, BoardRect::new(5.0, 5.0, 20.0, 40.0));
    assert_eq!(stroke.bounds(), BoardRect::new(5.0, 5.0, 20.0, 40.0));

    let mut text = BoardItem {
        kind: BoardItemKind::Text,
        text: Some("Hi".to_owned()),
        font_size: 20.0,
        width: 30.0,
        height: 25.0,
        ..BoardItem::default()
    };
    let from = text.bounds();
    text.resize(from, BoardRect::new(0.0, 0.0, 60.0, 30.0));
    assert_eq!(text.font_size, 40.0);
    assert_eq!(text.width, 60.0);
    assert_eq!(text.height, 50.0);
}

#[test]
fn board_round_trips_compactly_through_store_and_cleans_unused_images() {
    let temp = TempDir::new().unwrap();
    let store = WhiteboardStore::new(temp.path().join("board"));
    assert_eq!(store.load().all_items().count(), 0);

    let image = temp.path().join("source.PNG");
    fs::write(&image, [1, 2, 3]).unwrap();
    let copied = store.import_image(&image).unwrap();
    assert!(copied.ends_with(".png"));
    assert_eq!(copied.len(), 36);
    fs::remove_file(&image).unwrap();
    fs::write(store.images_directory().join("unused.png"), [1]).unwrap();

    let mut board = Whiteboard {
        show_grid: true,
        columns: 4,
        rows: 3,
        ..Whiteboard::default()
    }
    .normalized();
    board.cells[0].items.push(stroke(&[(1.0, 2.0), (3.0, 4.0)]));
    board.cells[0].items.push(BoardItem {
        kind: BoardItemKind::Image,
        image_file: Some(copied.clone()),
        width: 10.0,
        height: 10.0,
        ..BoardItem::default()
    });
    board.cells[11].items.push(BoardItem {
        kind: BoardItemKind::Image,
        pokemon: Some("Pikachu".to_owned()),
        width: 10.0,
        height: 10.0,
        ..BoardItem::default()
    });
    board.cells[11].items.push(BoardItem {
        kind: BoardItemKind::Ellipse,
        filled: true,
        color: "#e03131".to_owned(),
        ..BoardItem::default()
    });
    store.save(&board).unwrap();

    let json = fs::read_to_string(store.board_file()).unwrap();
    assert!(!json.contains('\n'));
    assert!(json.contains("\"Ellipse\""));
    assert!(!suffixed(&store.board_file(), ".tmp").exists());
    let loaded = store.load();
    assert!(loaded.show_grid);
    assert_eq!(
        (loaded.columns, loaded.rows, loaded.cells.len()),
        (4, 3, 12)
    );
    assert_eq!(
        loaded.all_items().map(|item| item.kind).collect::<Vec<_>>(),
        [
            BoardItemKind::Stroke,
            BoardItemKind::Image,
            BoardItemKind::Image,
            BoardItemKind::Ellipse
        ]
    );
    assert_eq!(
        loaded.cells[0].items[0].points[1],
        BoardPoint::new(3.0, 4.0)
    );
    assert_eq!(
        loaded.cells[11].items[0].pokemon.as_deref(),
        Some("Pikachu")
    );
    assert!(loaded.cells[11].items[1].filled);

    store.delete_unused_images(&loaded).unwrap();
    assert!(store.image_path(&copied).unwrap().is_file());
    assert!(!store.images_directory().join("unused.png").exists());
    assert!(store.image_path("../board.json").is_none());
    assert!(store.image_path("..\\board.json").is_none());
    assert!(store.image_path("").is_none());
}

#[test]
fn corrupt_board_loads_normalized_empty_without_a_broken_backup() {
    let temp = TempDir::new().unwrap();
    let store = WhiteboardStore::new(temp.path());
    fs::create_dir_all(store.directory()).unwrap();
    fs::write(store.board_file(), "{ corrupt board").unwrap();

    let loaded = store.load();
    assert_eq!(loaded.all_items().count(), 0);
    assert_eq!(loaded.cells.len(), 6);
    assert!(!suffixed(&store.board_file(), ".broken").exists());
    assert_eq!(
        fs::read_to_string(store.board_file()).unwrap(),
        "{ corrupt board"
    );

    store.save(&loaded).unwrap();
    let saved = fs::read_to_string(store.board_file()).unwrap();
    assert!(!saved.contains('\n'));
    assert!(serde_json::from_str::<Value>(&saved).is_ok());
    assert!(!suffixed(&store.board_file(), ".tmp").exists());
    assert!(!suffixed(&store.board_file(), ".broken").exists());
}
