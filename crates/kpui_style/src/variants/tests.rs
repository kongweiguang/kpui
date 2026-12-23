// @author kongweiguang

use super::*;
use crate::palette::ColorVal;
use crate::schema::Sizing;

/// Builds a snapshot with baseline paint values for classifier tests.
fn sample_style() -> ResolvedStyle {
    ResolvedStyle {
        layout: LayoutStyle::new(),
        background: Color::BLACK,
        background_bottom: Color::BLACK,
        foreground: Color::WHITE,
        border_color: Color::TRANSPARENT,
        border_widths: Edges::all(Px(0.0)),
        corner_radii: Corners::all(Px(0.0)),
        font_size: Px(14.0),
        opacity: 1.0,
        elevation: Elevation::Flat,
    }
}

/// Asserts that the paint invalidation classification is symmetric.
fn assert_bidirectional(previous: &ResolvedStyle, next: &ResolvedStyle, expected: DirtyFlags) {
    assert_eq!(previous.diff_dirty_flags(next), expected);
    assert_eq!(next.diff_dirty_flags(previous), expected);
}

/// Locks the normative dirty-flag categories for resolved paint and layout changes.
#[test]
fn invalidation_classifier_matches_every_normative_row_bidirectionally() {
    let base = sample_style();
    assert_eq!(base.diff_dirty_flags(&base), DirtyFlags::NONE);

    let mut background = base;
    background.background = Color::from_rgba8_unpremultiplied(32, 64, 128, 255);
    background.background_bottom = background.background;
    assert_bidirectional(&base, &background, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

    let mut gradient = base;
    gradient.background_bottom = Color::from_rgba8_unpremultiplied(10, 20, 30, 255);
    assert_bidirectional(&base, &gradient, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

    let mut elevated = base;
    elevated.elevation = Elevation::Low;
    assert_bidirectional(&base, &elevated, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

    let mut border_color = base;
    border_color.border_color = Color::WHITE;
    assert_bidirectional(&base, &border_color, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

    let mut radius = base;
    radius.corner_radii = Corners::all(Px(6.0));
    assert_bidirectional(
        &base,
        &radius,
        DirtyFlags::PAINT | DirtyFlags::DAMAGE | DirtyFlags::SPATIAL,
    );

    let mut opacity_half = base;
    opacity_half.opacity = 0.5;
    let threshold = DirtyFlags::COMPOSITE
        | DirtyFlags::SPATIAL
        | DirtyFlags::SEMANTICS
        | DirtyFlags::PAINT
        | DirtyFlags::DAMAGE;
    assert_bidirectional(&base, &opacity_half, threshold);

    let mut opacity_six = base;
    opacity_six.opacity = 0.6;
    assert_bidirectional(
        &opacity_half,
        &opacity_six,
        DirtyFlags::COMPOSITE | DirtyFlags::PAINT | DirtyFlags::DAMAGE,
    );

    let mut opacity_zero = base;
    opacity_zero.opacity = 0.0;
    assert_bidirectional(&opacity_half, &opacity_zero, threshold);

    let layout_flags = DirtyFlags::MEASURE
        | DirtyFlags::PLACE
        | DirtyFlags::SPATIAL
        | DirtyFlags::PAINT
        | DirtyFlags::DAMAGE
        | DirtyFlags::SEMANTICS;
    let mut border_width = base;
    border_width.border_widths = Edges::all(Px(1.0));
    assert_bidirectional(&base, &border_width, layout_flags);

    let mut font_size = base;
    font_size.font_size = Px(15.0);
    assert_bidirectional(&base, &font_size, layout_flags);

    let mut padded = base;
    padded.layout = LayoutStyle::new()
        .with_width(Sizing::Fixed(Px(160.0)))
        .with_padding(Edges::all(Px(8.0)));
    assert_bidirectional(&base, &padded, layout_flags);
}

/// Verifies disabled, active, focus-visible, selected, and hover precedence.
#[test]
fn state_precedence_is_stable_when_rules_are_inserted_in_any_order() {
    let red = ColorVal::literal(Color::from_rgba8_unpremultiplied(255, 0, 0, 255));
    let green = ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 255, 0, 255));
    let blue = ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 255, 255));
    let variants = VariantSet::new()
        .with_rule(
            StateMask::DISABLED,
            PaintOverride::new().with_background(ColorVal::literal(Color::BLACK)),
        )
        .with_rule(
            StateMask::ACTIVE,
            PaintOverride::new().with_background(ColorVal::literal(Color::WHITE)),
        )
        .with_rule(
            StateMask::FOCUS_VISIBLE,
            PaintOverride::new().with_background(red),
        )
        .with_rule(
            StateMask::SELECTED,
            PaintOverride::new().with_background(green),
        )
        .with_rule(StateMask::HOVER, PaintOverride::new().with_background(blue));

    let all = StateMask(
        StateMask::DISABLED.0
            | StateMask::ACTIVE.0
            | StateMask::FOCUS_VISIBLE.0
            | StateMask::SELECTED.0
            | StateMask::HOVER.0,
    );
    let active = StateMask(
        StateMask::ACTIVE.0
            | StateMask::FOCUS_VISIBLE.0
            | StateMask::SELECTED.0
            | StateMask::HOVER.0,
    );
    let focus = StateMask(StateMask::FOCUS_VISIBLE.0 | StateMask::SELECTED.0 | StateMask::HOVER.0);
    let selected = StateMask(StateMask::SELECTED.0 | StateMask::HOVER.0);
    let base = PaintStyle::new();
    assert_eq!(
        variants.apply(all, base).background(),
        ColorVal::literal(Color::BLACK)
    );
    assert_eq!(
        variants.apply(active, base).background(),
        ColorVal::literal(Color::WHITE)
    );
    assert_eq!(variants.apply(focus, base).background(), red);
    assert_eq!(variants.apply(selected, base).background(), green);
    assert_eq!(variants.apply(StateMask::HOVER, base).background(), blue);
}

/// Verifies state rules update both border widths and corner radii.
#[test]
fn border_width_and_corner_radius_overrides_are_applied() {
    let widths = Edges::all(Px(2.0));
    let radii = Corners::all(Px(5.0));
    let variants = VariantSet::new().with_rule(
        StateMask::HOVER,
        PaintOverride::new()
            .with_border_widths(widths)
            .with_corner_radii(radii),
    );
    let applied = variants.apply(StateMask::HOVER, PaintStyle::new());
    assert_eq!(applied.border_widths(), widths);
    assert_eq!(applied.corner_radii(), radii);
}

/// Preserves both resolved gradient stops and the elevation token through style interning.
#[test]
fn vertical_gradient_and_elevation_survive_style_resolution() {
    let top = Color::from_rgba8_unpremultiplied(12, 34, 56, 255);
    let bottom = Color::from_rgba8_unpremultiplied(78, 90, 123, 255);
    let mut table = crate::StyleTable::new();
    let style = StyleEntry::new().with_paint(
        PaintStyle::new()
            .with_vertical_gradient(ColorVal::literal(top), ColorVal::literal(bottom))
            .with_elevation(Elevation::Modal),
    );
    let id = table.intern(style).unwrap();
    let resolved = table
        .resolve(id, StateMask::NONE, &crate::Palette::dark_default())
        .unwrap();
    assert_eq!(resolved.background_gradient(), (top, bottom));
    assert_eq!(resolved.elevation(), Elevation::Modal);
}
