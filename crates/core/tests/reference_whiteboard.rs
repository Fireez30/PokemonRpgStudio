use pokemon_rpg_studio_core::models::{
    BoardCell, BoardItem, BoardItemKind, BoardPoint, BoardRect, Whiteboard,
};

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

fn rectangle() -> BoardItem {
    BoardItem {
        kind: BoardItemKind::Rectangle,
        width: 100.0,
        height: 100.0,
        ..BoardItem::default()
    }
}

#[test]
fn stroke_hit_test_follows_the_line() {
    let stroke = stroke(&[(0.0, 0.0), (100.0, 0.0)]);
    assert!(stroke.hit_test(BoardPoint::new(50.0, 3.0), 2.0));
    assert!(!stroke.hit_test(BoardPoint::new(50.0, 10.0), 2.0));
    assert_eq!(stroke.bounds(), BoardRect::new(0.0, 0.0, 100.0, 0.0));
    assert_eq!(
        BoardItem::distance_to_segment(
            BoardPoint::new(2.0, 2.0),
            BoardPoint::new(0.0, 0.0),
            BoardPoint::new(0.0, 0.0),
        ),
        BoardItem::distance(BoardPoint::new(2.0, 2.0), BoardPoint::new(0.0, 0.0))
    );
}

#[test]
fn topmost_item_is_hit_first() {
    let mut cell = BoardCell::default();
    cell.items.push(rectangle());
    cell.items.push(BoardItem {
        kind: BoardItemKind::Image,
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
        ..BoardItem::default()
    });
    let hit = cell.hit_test(BoardPoint::new(60.0, 60.0), 0.0).unwrap();
    assert!(std::ptr::eq(hit, &cell.items[1]));
    let hit = cell.hit_test(BoardPoint::new(10.0, 10.0), 0.0).unwrap();
    assert!(std::ptr::eq(hit, &cell.items[0]));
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
    let (cell, item) = board.hit_test(BoardPoint::new(115.0, 115.0), 0.0).unwrap();
    assert_eq!(cell, 4);
    assert!(std::ptr::eq(item, &board.cells[4].items[0]));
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
    let json = r#"{"Items":[{"Kind":"Rectangle","X":-100,"Y":-50,"Width":1000,"Height":200}],"ShowGrid":true}"#;
    let board = Whiteboard::from_json(json).unwrap();
    assert_eq!(board.legacy_items, None);
    assert!(board.show_grid);
    assert_eq!(
        board.cells.len(),
        (Whiteboard::DEFAULT_ROWS * Whiteboard::DEFAULT_COLUMNS) as usize
    );
    assert_eq!(board.cells[0].items.len(), 1);
    assert_eq!(
        board.cells[0].items[0].bounds(),
        BoardRect::new(40.0, 40.0, 1000.0, 200.0)
    );
    assert_eq!(board.cell_size, 1080.0);
    let root: serde_json::Value = serde_json::from_str(&board.to_json().unwrap()).unwrap();
    assert!(root.get("Items").is_none());
    assert!(root.get("Cells").is_some());

    let boxed = Whiteboard::from_json(
        r#"{"Boxes":[{"Title":"Map","Items":[{"Kind":"Text","Text":"A"}]},null,{},{}],"Columns":2}"#,
    )
    .unwrap();
    assert_eq!(boxed.legacy_boxes, None);
    assert_eq!((boxed.columns, boxed.rows, boxed.cells.len()), (2, 2, 4));
    assert_eq!(boxed.cells[0].items[0].text.as_deref(), Some("A"));
    assert_eq!(boxed.cell_size, 800.0);
}

#[test]
fn move_and_resize() {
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
fn board_round_trips_through_json() {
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
        image_file: Some("copied.png".to_owned()),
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

    let json = board.to_json().unwrap();
    assert!(json.contains("\"Ellipse\""));
    let loaded = Whiteboard::from_json(&json).unwrap();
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
}

#[test]
fn rectangle_helpers_and_normalization_edges() {
    let rect = BoardRect::from_points(BoardPoint::new(10.0, 20.0), BoardPoint::new(-2.0, 5.0));
    assert_eq!(rect, BoardRect::new(-2.0, 5.0, 12.0, 15.0));
    assert_eq!(
        rect.union(BoardRect::new(20.0, 30.0, 5.0, 5.0)),
        BoardRect::new(-2.0, 5.0, 27.0, 30.0)
    );
    assert!(rect.contains(BoardPoint::new(-3.0, 5.0), 1.0));

    let mut board = Whiteboard {
        cell_size: f64::NAN,
        grid_size: 0.0,
        columns: 0,
        rows: -4,
        ..Whiteboard::default()
    }
    .normalized();
    assert_eq!(board.cell_size, Whiteboard::DEFAULT_CELL_SIZE);
    assert_eq!(board.grid_size, 50.0);
    assert_eq!((board.columns, board.rows), (1, 1));
    assert_eq!(board.cells.len(), 1);
    board.cells.push(BoardCell::default());
    board.normalize();
    assert_eq!(
        board.rows, 2,
        "extra cells gain rows rather than being dropped"
    );
}
