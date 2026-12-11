//! tmux window layouts (`#{window_layout}`), so a recorded layout can leave out the sidebar.
//!
//! Keep the input format: native JSON V2, or legacy `checksum,WxH,X,Y` cells with pane ids
//! and `{cells}` / `[cells]` splits. The format is detected once, when the layout is parsed.

mod json_v2;
mod legacy;
mod tree;

use anyhow::{Result, ensure};
use tree::{Cell, Node, pane_id};

/// The format a layout arrived in, which decides how it is validated and written back.
#[derive(Clone, Copy)]
enum Format {
    Legacy,
    JsonV2,
}

struct Layout {
    format: Format,
    root: Cell,
}

impl Layout {
    /// Check geometry shared by every format, then the context specific to this one.
    fn validate(&self) -> Result<()> {
        tree::validate(&self.root)?;
        match self.format {
            Format::Legacy => Ok(()),
            Format::JsonV2 => json_v2::validate(&self.root),
        }
    }

    fn serialize(&self) -> Result<String> {
        match self.format {
            Format::Legacy => Ok(legacy::serialize(&self.root)),
            Format::JsonV2 => json_v2::serialize(&self.root),
        }
    }
}

fn parse(layout: &str) -> Result<Layout> {
    let layout = layout.trim_start();
    let format = if layout.starts_with('{') {
        Format::JsonV2
    } else {
        Format::Legacy
    };
    let root = match format {
        Format::Legacy => legacy::parse(layout)?,
        Format::JsonV2 => json_v2::parse(layout)?,
    };
    let layout = Layout { format, root };
    layout.validate()?;
    Ok(layout)
}

/// The layout without the given panes, whose space goes to their neighbours as when tmux closes
/// a pane. Every other pane keeps its place and order.
pub fn without(layout: &str, panes: &[&str]) -> Result<String> {
    let mut parsed = parse(layout)?;
    for pane in panes {
        let id = pane_id(pane)?;
        ensure!(
            parsed.root.node != Node::Pane(id),
            "cannot remove the only pane {pane} from layout {layout:?}"
        );
        ensure!(
            tree::remove(&mut parsed.root, id),
            "pane {pane} is not in layout {layout:?}"
        );
    }
    parsed.validate()?;
    parsed.serialize()
}

/// The number of panes a layout holds.
#[cfg(test)]
pub fn panes(layout: &str) -> Result<usize> {
    fn count(cell: &Cell) -> usize {
        match &cell.node {
            Node::Pane(_) => 1,
            Node::Row(children) | Node::Column(children) => children.iter().map(count).sum(),
        }
    }
    Ok(count(&parse(layout)?.root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_sidebar_removal_preserves_native_pane_metadata_and_order() {
        // Captured from tmux 3.8. I identifies the sidebar; i controls restore mapping.
        let layout = r#"{"V":2,"L":{"t":"h","w":234,"h":86,"x":0,"y":0,"c":[{"t":"p","w":38,"h":86,"x":0,"y":0,"a":true,"i":0,"I":"%9"},{"t":"p","w":126,"h":86,"x":39,"y":0,"l":0,"i":1,"I":"%0"},{"t":"p","w":68,"h":86,"x":166,"y":0,"l":1,"i":2,"I":"%3"}]}}"#;
        let expected = r#"{"V":2,"L":{"t":"h","w":234,"h":86,"x":0,"y":0,"c":[{"t":"p","w":165,"h":86,"x":0,"y":0,"l":0,"i":1,"I":"%0"},{"t":"p","w":68,"h":86,"x":166,"y":0,"l":1,"i":2,"I":"%3"}]}}"#;
        let stripped = without(layout, &["%9"]).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
        assert_eq!(panes(&stripped).unwrap(), 2);
    }

    #[test]
    fn malformed_json_layouts_fail_instead_of_becoming_restore_data() {
        let layout = r#"{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":38,"h":24,"x":0,"y":0,"a":true,"i":0,"I":"%9"},{"t":"p","w":41,"h":24,"x":39,"y":0,"l":0,"i":1,"I":"%3"}]}}"#;
        for invalid in [
            layout.replace("\"V\":2", "\"V\":3"),
            layout.replace("\"V\":2", "\"V\":null"),
            layout.replace("\"t\":\"h\"", "\"t\":\"unknown\""),
            layout.replace("\"w\":38", "\"w\":0"),
            layout.replace("\"w\":38", "\"w\":37"),
            layout.replace("\"x\":39", "\"x\":40"),
            layout.replace("\"i\":1", "\"i\":0"),
            layout.replace("\"I\":\"%3\"", "\"I\":\"%9\""),
            layout.replace("\"l\":0", "\"a\":true"),
            layout.replace("\"i\":1", "\"i\":2147483648"),
            layout.replace("\"l\":0", "\"unknown\":0"),
            layout.replace("\"l\":0", "\"l\":null"),
            layout.replace("\"l\":0", "\"c\":[]"),
            layout.replace("\"l\":0", "\"c\":null"),
            layout.replace("\"i\":1,", ""),
            layout.replace("\"I\":\"%3\"", "\"I\":\"3\""),
            format!("{layout} trailing"),
            "{\"V\":2}".into(),
        ] {
            assert!(without(&invalid, &[]).is_err(), "accepted {invalid}");
        }
        assert!(without(layout, &["%99"]).is_err());
        assert!(without(layout, &["%9", "%3"]).is_err());
    }

    #[test]
    fn json_nested_splits_collapse_to_one_pane_with_its_context() {
        let layout = r#"{"V":2,"L":{"t":"h","w":120,"h":40,"x":0,"y":0,"c":[{"t":"p","w":38,"h":40,"x":0,"y":0,"i":0,"I":"%5"},{"t":"v","w":81,"h":40,"x":39,"y":0,"c":[{"t":"p","w":81,"h":20,"x":39,"y":0,"l":0,"i":3,"I":"%6"},{"t":"h","w":81,"h":19,"x":39,"y":21,"c":[{"t":"p","w":40,"h":19,"x":39,"y":21,"i":2,"I":"%7"},{"t":"p","w":40,"h":19,"x":80,"y":21,"a":true,"i":1,"I":"%8"}]}]}]}}"#;
        let expected = r#"{"V":2,"L":{"t":"v","w":120,"h":40,"x":0,"y":0,"c":[{"t":"p","w":120,"h":20,"x":0,"y":0,"l":0,"i":3,"I":"%6"},{"t":"h","w":120,"h":19,"x":0,"y":21,"c":[{"t":"p","w":79,"h":19,"x":0,"y":21,"i":2,"I":"%7"},{"t":"p","w":40,"h":19,"x":80,"y":21,"a":true,"i":1,"I":"%8"}]}]}}"#;
        let stripped = without(layout, &["%5"]).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
        let stripped = without(&stripped, &["%7", "%6"]).unwrap();
        let expected =
            r#"{"V":2,"L":{"t":"p","w":120,"h":40,"x":0,"y":0,"a":true,"i":1,"I":"%8"}}"#;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
        assert_eq!(panes(&stripped).unwrap(), 1);
        // Removing the trailing child of a nested row and then column grows towards the end.
        let stripped = without(layout, &["%8", "%7", "%5"]).unwrap();
        let expected = r#"{"V":2,"L":{"t":"p","w":120,"h":40,"x":0,"y":0,"l":0,"i":3,"I":"%6"}}"#;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
    }

    #[test]
    fn removing_the_last_tile_of_a_nested_split_keeps_its_float_and_reclaims_space() {
        let layout = r#"{"V":2,"L":{"t":"v","w":80,"h":24,"x":0,"y":0,"c":[{"t":"h","w":80,"h":11,"x":0,"y":0,"c":[{"t":"p","w":80,"h":11,"x":0,"y":0,"i":0,"I":"%5"},{"t":"p","w":20,"h":5,"x":4,"y":2,"a":true,"i":2,"z":0,"I":"%8"}]},{"t":"p","w":80,"h":12,"x":0,"y":12,"i":1,"I":"%6"}]}}"#;
        let expected = r#"{"V":2,"L":{"t":"v","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":20,"h":5,"x":4,"y":2,"a":true,"i":2,"z":0,"I":"%8"},{"t":"p","w":80,"h":24,"x":0,"y":0,"i":1,"I":"%6"}]}}"#;
        let stripped = without(layout, &["%5"]).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
    }

    #[test]
    fn json_floating_context_and_geometry_do_not_take_tiled_space() {
        let layout = r#"{"V":2,"L":{"t":"h","w":120,"h":40,"x":0,"y":0,"c":[{"t":"p","w":38,"h":40,"x":0,"y":0,"i":0,"I":"%5"},{"t":"p","w":20,"h":10,"x":-2,"y":4,"a":true,"i":2,"z":0,"I":"%8"},{"t":"p","w":81,"h":40,"x":39,"y":0,"l":0,"i":1,"I":"%6"}]}}"#;
        let stripped = without(layout, &["%5"]).unwrap();
        // The float keeps its signed offsets and z-index when the sidebar's neighbour grows.
        let expected = r#"{"V":2,"L":{"t":"h","w":120,"h":40,"x":0,"y":0,"c":[{"t":"p","w":20,"h":10,"x":-2,"y":4,"a":true,"i":2,"z":0,"I":"%8"},{"t":"p","w":120,"h":40,"x":0,"y":0,"l":0,"i":1,"I":"%6"}]}}"#;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
        let stripped = without(&stripped, &["%6"]).unwrap();
        let expected =
            r#"{"V":2,"L":{"t":"p","w":20,"h":10,"x":-2,"y":4,"a":true,"i":2,"z":0,"I":"%8"}}"#;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&stripped).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
        let stripped = without(layout, &["%8"]).unwrap();
        assert_eq!(panes(&stripped).unwrap(), 2);
        assert!(stripped.contains("\"w\":38"));
        assert!(stripped.contains("\"w\":81"));
    }

    /// Written by tmux 3.7c: a 38-column sidebar (%3), then %0, then %1 above %2.
    const WITH_SIDEBAR: &str =
        "1846,120x40,0,0{38x40,0,0,3,40x40,39,0,0,40x40,80,0[40x20,80,0,1,40x19,80,21,2]}";

    #[test]
    fn tmux_checksums_are_reproduced() {
        assert_eq!(
            parse(WITH_SIDEBAR).unwrap().root.to_string(),
            &WITH_SIDEBAR[5..]
        );
        assert!(parse(&WITH_SIDEBAR.replacen("1846", "1847", 1)).is_err());
        assert_eq!(panes(WITH_SIDEBAR).unwrap(), 4);
        // A one-pane window.
        assert_eq!(panes("b25d,80x24,0,0,0").unwrap(), 1);
    }

    #[test]
    fn a_sidebar_gives_its_columns_to_the_pane_beside_it() {
        let stripped = without(WITH_SIDEBAR, &["%3"]).unwrap();
        let body = "120x40,0,0{79x40,0,0,0,40x40,80,0[40x20,80,0,1,40x19,80,21,2]}";
        assert_eq!(stripped, format!("{:04x},{body}", legacy::checksum(body)));
        assert_eq!(panes(&stripped).unwrap(), 3);
    }

    #[test]
    fn a_split_left_with_one_pane_becomes_that_pane_across_every_level() {
        // Sidebar and one pane: what is left is the pane at full size.
        let body = "120x40,0,0{38x40,0,0,5,81x40,39,0,6}";
        let layout = format!("{:04x},{body}", legacy::checksum(body));
        let stripped = without(&layout, &["%5"]).unwrap();
        assert_eq!(&stripped[5..], "120x40,0,0,6");
        // Sidebar beside a column: every pane of the column widens to the left.
        let body = "120x40,0,0{38x40,0,0,5,81x40,39,0[81x20,39,0,6,81x19,39,21{40x19,39,21,7,40x19,80,21,8}]}";
        let layout = format!("{:04x},{body}", legacy::checksum(body));
        let stripped = without(&layout, &["%5"]).unwrap();
        assert_eq!(
            &stripped[5..],
            "120x40,0,0[120x20,0,0,6,120x19,0,21{79x19,0,21,7,40x19,80,21,8}]"
        );
        // The last pane of a column gives its rows to the one above.
        let body = "80x24,0,0[80x12,0,0,1,80x11,0,13,2]";
        let layout = format!("{:04x},{body}", legacy::checksum(body));
        assert_eq!(&without(&layout, &["%2"]).unwrap()[5..], "80x24,0,0,1");
    }

    fn json_value(layout: &str) -> serde_json::Value {
        serde_json::from_str(layout).unwrap()
    }

    #[test]
    fn removing_nothing_round_trips_each_format() {
        assert_eq!(without(WITH_SIDEBAR, &[]).unwrap(), WITH_SIDEBAR);
        // Native JSON with pane context, a float with signed offsets and a nested split.
        let layout = r#"{"V":2,"L":{"t":"v","w":120,"h":40,"x":0,"y":0,"c":[{"t":"h","w":120,"h":20,"x":0,"y":0,"c":[{"t":"p","w":59,"h":20,"x":0,"y":0,"a":true,"i":0,"I":"%5"},{"t":"p","w":60,"h":20,"x":60,"y":0,"l":0,"i":1,"I":"%6"},{"t":"p","w":20,"h":10,"x":-2,"y":-3,"i":3,"z":0,"I":"%8"}]},{"t":"p","w":120,"h":19,"x":0,"y":21,"i":2,"I":"%7"}]}}"#;
        assert_eq!(
            json_value(&without(layout, &[]).unwrap()),
            json_value(layout)
        );
    }

    #[test]
    fn the_input_format_is_kept_even_when_a_split_collapses() {
        let body = "120x40,0,0{38x40,0,0,5,81x40,39,0,6}";
        let legacy_layout = format!("{:04x},{body}", legacy::checksum(body));
        let stripped = without(&legacy_layout, &["%5"]).unwrap();
        assert!(!stripped.starts_with('{'));
        assert_eq!(parse(&stripped).unwrap().root.to_string(), "120x40,0,0,6");

        let json = r#"{"V":2,"L":{"t":"h","w":120,"h":40,"x":0,"y":0,"c":[{"t":"p","w":38,"h":40,"x":0,"y":0,"i":0,"I":"%5"},{"t":"p","w":81,"h":40,"x":39,"y":0,"i":1,"I":"%6"}]}}"#;
        let stripped = without(json, &["%5"]).unwrap();
        assert!(stripped.starts_with('{'));
        assert_eq!(
            json_value(&stripped),
            json_value(r#"{"V":2,"L":{"t":"p","w":120,"h":40,"x":0,"y":0,"i":1,"I":"%6"}}"#)
        );
    }

    #[test]
    fn leading_whitespace_is_accepted_and_dropped_in_both_formats() {
        let stripped = without(&format!(" \n\t{WITH_SIDEBAR}"), &["%3"]).unwrap();
        assert_eq!(stripped, without(WITH_SIDEBAR, &["%3"]).unwrap());
        assert_eq!(panes(&format!("\n{WITH_SIDEBAR}")).unwrap(), 4);

        let json = r#"{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":38,"h":24,"x":0,"y":0,"i":0,"I":"%9"},{"t":"p","w":41,"h":24,"x":39,"y":0,"i":1,"I":"%3"}]}}"#;
        let stripped = without(&format!(" \n\t{json}"), &["%9"]).unwrap();
        assert!(stripped.starts_with('{'));
        assert_eq!(panes(&format!("\n{json}")).unwrap(), 2);
        // JSON ignores trailing whitespace; a legacy body does not.
        assert_eq!(panes(&format!("{json}\n")).unwrap(), 2);
        assert!(panes(&format!("{WITH_SIDEBAR}\n")).is_err());
    }

    #[test]
    fn only_floating_panes_may_have_negative_offsets() {
        let tiled = r#"{"V":2,"L":{"t":"p","w":80,"h":24,"x":-1,"y":0,"i":0,"I":"%1"}}"#;
        assert!(without(tiled, &[]).is_err());
        let float = r#"{"V":2,"L":{"t":"p","w":80,"h":24,"x":-1,"y":-2,"i":0,"z":0,"I":"%1"}}"#;
        assert_eq!(json_value(&without(float, &[]).unwrap()), json_value(float));
        let far = float.replace("\"x\":-1", "\"x\":-10001");
        assert!(without(&far, &[]).is_err());
        // Legacy cells carry unsigned offsets only.
        let body = "80x24,-1,0,0";
        assert!(without(&format!("{:04x},{body}", legacy::checksum(body)), &[]).is_err());
    }

    #[test]
    fn unknown_or_only_panes_fail() {
        assert!(without(WITH_SIDEBAR, &["%9"]).is_err());
        assert!(without("b25d,80x24,0,0,0", &["%0"]).is_err());
        assert!(without(WITH_SIDEBAR, &["3"]).is_err());
        assert!(parse("garbage").is_err());
    }
}
