//! Work package: foundation. Implements 2.8 (diagnostics and fixes) and `DiagId` of 2.7. `Span` and `SourceMap` are in
//! `lang/sourcemap.rs`.

use serde::{Deserialize, Serialize};

use crate::doc::Op;
use crate::ids::{InstId, Loc};

/// fingerprint of (code, location, subject instance)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DiagId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diag {
    /// "E-UNIT-MISSING", "E-STAIR-NOFIT", "W-RANGE-UNUSUAL"
    pub code: &'static str,
    pub severity: Severity,
    pub subject: Option<InstId>,
    pub at: Option<Loc>,
    pub message: String,
    pub notes: Vec<(Option<Loc>, String)>,
    /// machine-applicable
    pub fixes: Vec<Fix>,
}

/// 10.2: a fix is an edit like any other
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fix {
    pub title: String,
    pub ops: Vec<Op>,
}

/// The diagnostic code names of this document, one constant each. `E-` is an error, `W-` a warning, `N-` a note.
pub mod codes {
    /// `E-ANCHOR`: sections 3.1, 3.5, 4.2, 4.3, 9.5.
    pub const E_ANCHOR: &str = "E-ANCHOR";
    /// `E-ASSET-TOO-LARGE`: section 10.6.
    pub const E_ASSET_TOO_LARGE: &str = "E-ASSET-TOO-LARGE";
    /// `E-CATALOG-NEWER`: section 10.5.
    pub const E_CATALOG_NEWER: &str = "E-CATALOG-NEWER";
    /// `E-CLASS-CONTRACT`: section 9.4.
    pub const E_CLASS_CONTRACT: &str = "E-CLASS-CONTRACT";
    /// `E-COMMENT`: section 9.5.
    pub const E_COMMENT: &str = "E-COMMENT";
    /// `E-CYCLE`: sections 3.2, 3.5.
    pub const E_CYCLE: &str = "E-CYCLE";
    /// `E-DEFINE-RECURSIVE`: section 3.3.
    pub const E_DEFINE_RECURSIVE: &str = "E-DEFINE-RECURSIVE";
    /// `E-DEPTH`: section 3.3.
    pub const E_DEPTH: &str = "E-DEPTH";
    /// `E-DORMER-ABOVE-RIDGE`: sections 6.7, 6.11.
    pub const E_DORMER_ABOVE_RIDGE: &str = "E-DORMER-ABOVE-RIDGE";
    /// `E-DORMER-OFF-FACE`: section 6.7.
    pub const E_DORMER_OFF_FACE: &str = "E-DORMER-OFF-FACE";
    /// `E-ENUM-QUOTED`: section 9.5.
    pub const E_ENUM_QUOTED: &str = "E-ENUM-QUOTED";
    /// `E-EXPR-STORED`: section 2.4.
    pub const E_EXPR_STORED: &str = "E-EXPR-STORED";
    /// `E-FIELD-TOO-LARGE`: section 10.6.
    pub const E_FIELD_TOO_LARGE: &str = "E-FIELD-TOO-LARGE";
    /// `E-FLOOR-DUP`: section 4.7.
    pub const E_FLOOR_DUP: &str = "E-FLOOR-DUP";
    /// `E-FLOOR-OUTLINE`: section 4.7.
    pub const E_FLOOR_OUTLINE: &str = "E-FLOOR-OUTLINE";
    /// `E-FORMAT-NEWER`: section 10.5.
    pub const E_FORMAT_NEWER: &str = "E-FORMAT-NEWER";
    /// `E-IMPORT-BASE`: section 10.4.
    pub const E_IMPORT_BASE: &str = "E-IMPORT-BASE";
    /// `E-INSTANCE-LIMIT`: section 3.3.
    pub const E_INSTANCE_LIMIT: &str = "E-INSTANCE-LIMIT";
    /// `E-INTERNAL`: sections 3.5, 5.4.
    pub const E_INTERNAL: &str = "E-INTERNAL";
    /// `E-KIND-UNKNOWN`: sections 9.2, 9.5.
    pub const E_KIND_UNKNOWN: &str = "E-KIND-UNKNOWN";
    /// `E-MIRROR-HOST`: section 4.2.
    pub const E_MIRROR_HOST: &str = "E-MIRROR-HOST";
    /// `E-NAME-CLASS`: sections 3.1, 8.6, 9.5.
    pub const E_NAME_CLASS: &str = "E-NAME-CLASS";
    /// `E-NAME-DUP`: sections 3.1, 9.2, 9.5, 10.1.
    pub const E_NAME_DUP: &str = "E-NAME-DUP";
    /// `E-NAME-HOST`: section 3.1.
    pub const E_NAME_HOST: &str = "E-NAME-HOST";
    /// `E-NAME-SELF`: sections 3.1, 9.5.
    pub const E_NAME_SELF: &str = "E-NAME-SELF";
    /// `E-NAME-UNKNOWN`: sections 2.4, 3.1, 9.3.
    pub const E_NAME_UNKNOWN: &str = "E-NAME-UNKNOWN";
    /// `E-NEST`: sections 9.2, 9.5.
    pub const E_NEST: &str = "E-NEST";
    /// `E-ON-NOWHERE`: section 4.2.
    pub const E_ON_NOWHERE: &str = "E-ON-NOWHERE";
    /// `E-ON-UNEVEN`: sections 4.2, 6.9.
    pub const E_ON_UNEVEN: &str = "E-ON-UNEVEN";
    /// `E-OPENING-OFF-FACE`: sections 4.4, 12.3 (H1).
    pub const E_OPENING_OFF_FACE: &str = "E-OPENING-OFF-FACE";
    /// `E-OPENING-OVERLAP`: sections 4.4, 12.3 (H1).
    pub const E_OPENING_OVERLAP: &str = "E-OPENING-OVERLAP";
    /// `E-PARAM-BOTH`: sections 2.2, 4.2, 4.3, 9.5.
    pub const E_PARAM_BOTH: &str = "E-PARAM-BOTH";
    /// `E-PARSE`: section 9.1.
    pub const E_PARSE: &str = "E-PARSE";
    /// `E-PARSE-FIELD`: section 9.5.
    pub const E_PARSE_FIELD: &str = "E-PARSE-FIELD";
    /// `E-PATCH`: an edit that the text of a bare file cannot take; section 2.8.
    pub const E_PATCH: &str = "E-PATCH";
    /// `E-PATH`: section 5.3.
    pub const E_PATH: &str = "E-PATH";
    /// `E-PATH-MIXED`: section 9.3.
    pub const E_PATH_MIXED: &str = "E-PATH-MIXED";
    /// `E-RANGE`: sections 2.3, 3.5, 4.6, 8.4.
    pub const E_RANGE: &str = "E-RANGE";
    /// `E-REF-ABSENT`: sections 3.1, 3.5.
    pub const E_REF_ABSENT: &str = "E-REF-ABSENT";
    /// `E-REF-DANGLING`: sections 3.5, 10.2, 10.6.
    pub const E_REF_DANGLING: &str = "E-REF-DANGLING";
    /// `E-REF-INDEX`: section 3.1.
    pub const E_REF_INDEX: &str = "E-REF-INDEX";
    /// `E-RELATION`: section 9.5.
    pub const E_RELATION: &str = "E-RELATION";
    /// `E-RENAME-CAPTURE`: section 2.8.
    pub const E_RENAME_CAPTURE: &str = "E-RENAME-CAPTURE";
    /// `E-REQUIRE`: section 3.5.
    pub const E_REQUIRE: &str = "E-REQUIRE";
    /// `E-ROOF-ABUT-LOW`: sections 6.3, 6.11.
    pub const E_ROOF_ABUT_LOW: &str = "E-ROOF-ABUT-LOW";
    /// `E-ROOF-CLIFF`: section 6.5.
    pub const E_ROOF_CLIFF: &str = "E-ROOF-CLIFF";
    /// `E-ROOF-COMPLEX`: section 6.3.
    pub const E_ROOF_COMPLEX: &str = "E-ROOF-COMPLEX";
    /// `E-ROOF-EDGE-CONFLICT`: section 6.3.
    pub const E_ROOF_EDGE_CONFLICT: &str = "E-ROOF-EDGE-CONFLICT";
    /// `E-ROOF-GABLE-COMPLEX`: section 6.3.
    pub const E_ROOF_GABLE_COMPLEX: &str = "E-ROOF-GABLE-COMPLEX";
    /// `E-ROOF-JOIN-HIGHER`: section 6.4.
    pub const E_ROOF_JOIN_HIGHER: &str = "E-ROOF-JOIN-HIGHER";
    /// `E-ROOF-JOIN-PLATE`: sections 6.4, 6.11.
    pub const E_ROOF_JOIN_PLATE: &str = "E-ROOF-JOIN-PLATE";
    /// `E-ROOF-NEVER-MEETS`: section 6.4.
    pub const E_ROOF_NEVER_MEETS: &str = "E-ROOF-NEVER-MEETS";
    /// `E-ROOF-NO-EAVE`: section 6.2.
    pub const E_ROOF_NO_EAVE: &str = "E-ROOF-NO-EAVE";
    /// `E-ROOF-OPEN`: sections 6.3, 6.11.
    pub const E_ROOF_OPEN: &str = "E-ROOF-OPEN";
    /// `E-SHEET-OVERFLOW`: section 13.8.
    pub const E_SHEET_OVERFLOW: &str = "E-SHEET-OVERFLOW";
    /// `E-SKYLIGHT-OFF-FACE`: sections 6.8, 6.11, 12.3.
    pub const E_SKYLIGHT_OFF_FACE: &str = "E-SKYLIGHT-OFF-FACE";
    /// `E-SPACE-OPEN`: sections 4.7, 13.6.
    pub const E_SPACE_OPEN: &str = "E-SPACE-OPEN";
    /// `E-SPAN-MISS`: section 4.3.
    pub const E_SPAN_MISS: &str = "E-SPAN-MISS";
    /// `E-STAGE`: section 2.7.
    pub const E_STAGE: &str = "E-STAGE";
    /// `E-STAIR-NOFIT`: sections 2.8, 7.3, 7.6, 7.10.
    pub const E_STAIR_NOFIT: &str = "E-STAIR-NOFIT";
    /// `E-STAIR-SHORT`: sections 7.3, 7.10.
    pub const E_STAIR_SHORT: &str = "E-STAIR-SHORT";
    /// `E-STAIR-SPIRAL`: sections 7.8, 7.10.
    pub const E_STAIR_SPIRAL: &str = "E-STAIR-SPIRAL";
    /// `E-TEXT-UNITS`: section 2.2.
    pub const E_TEXT_UNITS: &str = "E-TEXT-UNITS";
    /// `E-THIN`: section 5.3.
    pub const E_THIN: &str = "E-THIN";
    /// `E-TILT-MEMBER`: section 4.2.
    pub const E_TILT_MEMBER: &str = "E-TILT-MEMBER";
    /// `E-TYPE`: sections 2.2, 3.5, 4.2, 8.6, 9.3, 9.5.
    pub const E_TYPE: &str = "E-TYPE";
    /// `E-TYPE-AMBIGUOUS`: section 2.2.
    pub const E_TYPE_AMBIGUOUS: &str = "E-TYPE-AMBIGUOUS";
    /// `E-TYPE-ELEV`: sections 3.5, 9.5.
    pub const E_TYPE_ELEV: &str = "E-TYPE-ELEV";
    /// `E-UNDER-PARTIAL`: section 4.5.
    pub const E_UNDER_PARTIAL: &str = "E-UNDER-PARTIAL";
    /// `E-UNDER-SLOPED`: section 4.5.
    pub const E_UNDER_SLOPED: &str = "E-UNDER-SLOPED";
    /// `E-UNIT-MISSING`: sections 2.2, 2.8, 3.5, 9.5.
    pub const E_UNIT_MISSING: &str = "E-UNIT-MISSING";
    /// `E-UNIT-SPACE`: section 9.1.
    pub const E_UNIT_SPACE: &str = "E-UNIT-SPACE";
    /// `N-AUTO-CLEAR`: sections 4.5, 12.7.
    pub const N_AUTO_CLEAR: &str = "N-AUTO-CLEAR";
    /// `N-AUTO-CUT`: sections 4.4, 4.5, 9.8.
    pub const N_AUTO_CUT: &str = "N-AUTO-CUT";
    /// `N-AUTO-LEVEL`: sections 4.5, 9.6.
    pub const N_AUTO_LEVEL: &str = "N-AUTO-LEVEL";
    /// `N-AUTO-UNDER`: section 4.5.
    pub const N_AUTO_UNDER: &str = "N-AUTO-UNDER";
    /// `N-DEFAULTS-BOUNDARY`: section 4.8.
    pub const N_DEFAULTS_BOUNDARY: &str = "N-DEFAULTS-BOUNDARY";
    /// `N-DEGRADED`: section 3.5.
    pub const N_DEGRADED: &str = "N-DEGRADED";
    /// `N-DOOR-SIDE`: sections 4.2, 9.6.
    pub const N_DOOR_SIDE: &str = "N-DOOR-SIDE";
    /// `N-GUARD-OMIT`: section 7.7.
    pub const N_GUARD_OMIT: &str = "N-GUARD-OMIT";
    /// `N-NAME-LATE`: section 2.4.
    pub const N_NAME_LATE: &str = "N-NAME-LATE";
    /// `N-ROOF-EAVE-STEP`: section 6.11.
    pub const N_ROOF_EAVE_STEP: &str = "N-ROOF-EAVE-STEP";
    /// `N-ROOF-STEP`: section 6.5.
    pub const N_ROOF_STEP: &str = "N-ROOF-STEP";
    /// `N-ROOM-FREE`: section 4.7.
    pub const N_ROOM_FREE: &str = "N-ROOM-FREE";
    /// `N-SEATED`: sections 4.5, 9.8.
    pub const N_SEATED: &str = "N-SEATED";
    /// `N-SHEET-STEPPED`: section 13.8.
    pub const N_SHEET_STEPPED: &str = "N-SHEET-STEPPED";
    /// `N-SLIVER`: section 5.3.
    pub const N_SLIVER: &str = "N-SLIVER";
    /// `N-STAIR-SPIRAL-SNAP`: section 7.8.
    pub const N_STAIR_SPIRAL_SNAP: &str = "N-STAIR-SPIRAL-SNAP";
    /// `N-WALL-CROSS`: section 4.6.
    pub const N_WALL_CROSS: &str = "N-WALL-CROSS";
    /// `W-ASSET-MISSING`: sections 10.6, 10.7.
    pub const W_ASSET_MISSING: &str = "W-ASSET-MISSING";
    /// `W-AT-Z`: section 4.2.
    pub const W_AT_Z: &str = "W-AT-Z";
    /// `W-CAP-PARTIAL`: sections 4.5, 6.6.
    pub const W_CAP_PARTIAL: &str = "W-CAP-PARTIAL";
    /// `W-CATALOG-UNPINNED`: section 4.8.
    pub const W_CATALOG_UNPINNED: &str = "W-CATALOG-UNPINNED";
    /// `W-CUT-LARGE`: section 4.5.
    pub const W_CUT_LARGE: &str = "W-CUT-LARGE";
    /// `W-DIM-UNLOCATED`: sections 13.7, 13.10.
    pub const W_DIM_UNLOCATED: &str = "W-DIM-UNLOCATED";
    /// `W-DOCUMENT-DUP`: section 8.1.
    pub const W_DOCUMENT_DUP: &str = "W-DOCUMENT-DUP";
    /// `W-EDGE-INDEX`: section 4.3.
    pub const W_EDGE_INDEX: &str = "W-EDGE-INDEX";
    /// `W-FUSE-MATERIAL`: section 4.5.
    pub const W_FUSE_MATERIAL: &str = "W-FUSE-MATERIAL";
    /// `W-MARK-DUP`: section 10.4.
    pub const W_MARK_DUP: &str = "W-MARK-DUP";
    /// `W-MODULE-UNPINNED`: section 4.8.
    pub const W_MODULE_UNPINNED: &str = "W-MODULE-UNPINNED";
    /// `W-NAME-RESERVED`: section 3.1.
    pub const W_NAME_RESERVED: &str = "W-NAME-RESERVED";
    /// `W-NEAR-ALIGNED`: sections 5.3, 12.7.
    pub const W_NEAR_ALIGNED: &str = "W-NEAR-ALIGNED";
    /// `W-ON-OUTSIDE`: sections 4.2, 9.3, 9.5.
    pub const W_ON_OUTSIDE: &str = "W-ON-OUTSIDE";
    /// `W-PARAM-UNKNOWN`: section 2.4.
    pub const W_PARAM_UNKNOWN: &str = "W-PARAM-UNKNOWN";
    /// `W-PATH-OPEN`: section 4.6.
    pub const W_PATH_OPEN: &str = "W-PATH-OPEN";
    /// `W-RANGE-UNUSUAL`: sections 2.3, 2.8, 3.5.
    pub const W_RANGE_UNUSUAL: &str = "W-RANGE-UNUSUAL";
    /// `W-REF-OPAQUE`: section 2.4.
    pub const W_REF_OPAQUE: &str = "W-REF-OPAQUE";
    /// `W-SHADOW`: section 3.1.
    pub const W_SHADOW: &str = "W-SHADOW";
    /// `W-SHADOW-BUILTIN`: sections 3.1, 9.4.
    pub const W_SHADOW_BUILTIN: &str = "W-SHADOW-BUILTIN";
    /// `W-STAIR-COMFORT`: section 7.3.
    pub const W_STAIR_COMFORT: &str = "W-STAIR-COMFORT";
    /// `W-SYMBOL-DRIFT`: section 9.4.
    pub const W_SYMBOL_DRIFT: &str = "W-SYMBOL-DRIFT";
    /// `W-TEXT-BEHIND`: sections 10.4, 10.7.
    pub const W_TEXT_BEHIND: &str = "W-TEXT-BEHIND";
    /// `W-WALL-NEAR`: sections 4.6, 9.5.
    pub const W_WALL_NEAR: &str = "W-WALL-NEAR";

    /// Every code above, sorted by name.
    pub const ALL: &[&str] = &[
        E_ANCHOR,
        E_ASSET_TOO_LARGE,
        E_CATALOG_NEWER,
        E_CLASS_CONTRACT,
        E_COMMENT,
        E_CYCLE,
        E_DEFINE_RECURSIVE,
        E_DEPTH,
        E_DORMER_ABOVE_RIDGE,
        E_DORMER_OFF_FACE,
        E_ENUM_QUOTED,
        E_EXPR_STORED,
        E_FIELD_TOO_LARGE,
        E_FLOOR_DUP,
        E_FLOOR_OUTLINE,
        E_FORMAT_NEWER,
        E_IMPORT_BASE,
        E_INSTANCE_LIMIT,
        E_INTERNAL,
        E_KIND_UNKNOWN,
        E_MIRROR_HOST,
        E_NAME_CLASS,
        E_NAME_DUP,
        E_NAME_HOST,
        E_NAME_SELF,
        E_NAME_UNKNOWN,
        E_NEST,
        E_ON_NOWHERE,
        E_ON_UNEVEN,
        E_OPENING_OFF_FACE,
        E_OPENING_OVERLAP,
        E_PARAM_BOTH,
        E_PARSE,
        E_PARSE_FIELD,
        E_PATCH,
        E_PATH,
        E_PATH_MIXED,
        E_RANGE,
        E_REF_ABSENT,
        E_REF_DANGLING,
        E_REF_INDEX,
        E_RELATION,
        E_RENAME_CAPTURE,
        E_REQUIRE,
        E_ROOF_ABUT_LOW,
        E_ROOF_CLIFF,
        E_ROOF_COMPLEX,
        E_ROOF_EDGE_CONFLICT,
        E_ROOF_GABLE_COMPLEX,
        E_ROOF_JOIN_HIGHER,
        E_ROOF_JOIN_PLATE,
        E_ROOF_NEVER_MEETS,
        E_ROOF_NO_EAVE,
        E_ROOF_OPEN,
        E_SHEET_OVERFLOW,
        E_SKYLIGHT_OFF_FACE,
        E_SPACE_OPEN,
        E_SPAN_MISS,
        E_STAGE,
        E_STAIR_NOFIT,
        E_STAIR_SHORT,
        E_STAIR_SPIRAL,
        E_TEXT_UNITS,
        E_THIN,
        E_TILT_MEMBER,
        E_TYPE,
        E_TYPE_AMBIGUOUS,
        E_TYPE_ELEV,
        E_UNDER_PARTIAL,
        E_UNDER_SLOPED,
        E_UNIT_MISSING,
        E_UNIT_SPACE,
        N_AUTO_CLEAR,
        N_AUTO_CUT,
        N_AUTO_LEVEL,
        N_AUTO_UNDER,
        N_DEFAULTS_BOUNDARY,
        N_DEGRADED,
        N_DOOR_SIDE,
        N_GUARD_OMIT,
        N_NAME_LATE,
        N_ROOF_EAVE_STEP,
        N_ROOF_STEP,
        N_ROOM_FREE,
        N_SEATED,
        N_SHEET_STEPPED,
        N_SLIVER,
        N_STAIR_SPIRAL_SNAP,
        N_WALL_CROSS,
        W_ASSET_MISSING,
        W_AT_Z,
        W_CAP_PARTIAL,
        W_CATALOG_UNPINNED,
        W_CUT_LARGE,
        W_DIM_UNLOCATED,
        W_DOCUMENT_DUP,
        W_EDGE_INDEX,
        W_FUSE_MATERIAL,
        W_MARK_DUP,
        W_MODULE_UNPINNED,
        W_NAME_RESERVED,
        W_NEAR_ALIGNED,
        W_ON_OUTSIDE,
        W_PARAM_UNKNOWN,
        W_PATH_OPEN,
        W_RANGE_UNUSUAL,
        W_REF_OPAQUE,
        W_SHADOW,
        W_SHADOW_BUILTIN,
        W_STAIR_COMFORT,
        W_SYMBOL_DRIFT,
        W_TEXT_BEHIND,
        W_WALL_NEAR,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_sorted_unique_and_start_with_their_severity() {
        assert!(codes::ALL.windows(2).all(|w| w[0] < w[1]));
        assert!(codes::ALL
            .iter()
            .all(|c| ["E-", "W-", "N-"].contains(&&c[..2])));
    }
}
