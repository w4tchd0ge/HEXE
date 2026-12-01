//! A request parameter (query, form, JSON, multipart, XML or cookie), and
//! its pivot provider (EG5, spec P3).

use crate::graph::edge::Count;
use crate::graph::node::NodeId;
use crate::graph::pivot::{HistoryFilter, Pivot, PivotAction, PivotGroup};
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::{Key, ParamLocation, ParamName};
use crate::graph::world::pivot::{PivotCx, PivotProvider};
use crate::graph::world::systems::Registry;
use crate::graph::world::World;

use super::endpoint::EndpointPlace;

/// Most other parameters a "same name elsewhere" count reads before it
/// says `N+` (spec P3: the bounded `N+` form, 500 cap).
pub const ELSEWHERE_CAP: usize = 500;

/// A request parameter. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// Where it lives.
    pub location: ParamLocation,
    /// Its name.
    pub name: ParamName,
}

impl Param {
    /// The name as the project-wide name node spells it (`NodeId::ParamName`):
    /// the bytes as text (lossy), a JSON path reduced to its last key.
    pub fn display_name(&self) -> String {
        display_name(self.location, &self.name)
    }
}

/// See [`Param::display_name`].
pub fn display_name(location: ParamLocation, name: &ParamName) -> String {
    let text = String::from_utf8_lossy(name.as_bytes()).into_owned();
    if location != ParamLocation::Json {
        return text;
    }
    let last = text
        .rsplit(['.', '/'])
        .next()
        .unwrap_or(&text)
        .trim_end_matches("[]")
        .trim_start_matches('$');
    if last.is_empty() {
        text
    } else {
        last.to_owned()
    }
}

impl Component for Param {
    const NAME: &'static str = "param";
}

/// Registers [`Param`] and its pivot provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Param>().titled("Parameter");
    r.pivot_provider(ParamPivots {
        requires: [CompName::of::<Param>()],
    });
}

/// The other parameter entities that carry `id`'s name (any endpoint, the
/// same kind of location: a cookie with cookies, the rest with the rest),
/// in world order, at most [`ELSEWHERE_CAP`] (`N+` past it).
pub fn same_name_elsewhere(world: &World, id: EntityId) -> (Vec<EntityId>, Count) {
    let Some(me) = world.get::<Param>(id) else {
        return (Vec::new(), Count::Exact(0));
    };
    let name = me.display_name();
    let cookie = me.location == ParamLocation::Cookie;
    let mut out = Vec::new();
    for (other, p) in world.iter::<Param>() {
        if other == id || (p.location == ParamLocation::Cookie) != cookie {
            continue;
        }
        if p.display_name() != name {
            continue;
        }
        if out.len() >= ELSEWHERE_CAP {
            return (out, Count::AtLeast(ELSEWHERE_CAP));
        }
        out.push(other);
    }
    let n = out.len();
    (out, Count::Exact(n))
}

/// The endpoint a parameter entity sits under.
pub fn param_endpoint(world: &World, id: EntityId) -> Option<EntityId> {
    world.keys_of(id).iter().find_map(|k| match k {
        Key::Param { endpoint, .. } => Some(*endpoint),
        _ => None,
    })
}

/// The built-in pivots of a parameter: the store derivation's whole-project
/// row (`→ requests carrying …`, wording and count unchanged), then the two
/// spec P3 additions at the end of the Related group.
struct ParamPivots {
    requires: [CompName; 1],
}

impl PivotProvider for ParamPivots {
    fn id(&self) -> &str {
        "builtin.param"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        let Some(env) = cx.env else {
            return Vec::new();
        };
        let Some(param) = cx.world.get::<Param>(id) else {
            return Vec::new();
        };
        let name = param.display_name();
        let sample = env.caps.neighbor_sample;
        let needle = format!("{name}=");
        let cookie = param.location == ParamLocation::Cookie;
        let mut out = Vec::new();
        if cookie {
            let filter = HistoryFilter {
                text: Some(needle.clone()),
                ..Default::default()
            };
            out.push(counted(
                cx,
                &filter,
                sample,
                format!("→ requests carrying cookie `{name}`"),
                PivotAction::FilterHistory(filter.clone()),
            ));
        } else {
            let count = HistoryFilter {
                text: Some(needle.clone()),
                search_bodies: true,
                ..Default::default()
            };
            out.push(counted(
                cx,
                &count,
                sample,
                format!("→ requests carrying `{name}`"),
                PivotAction::FilterHistory(HistoryFilter {
                    has_params: true,
                    ..count.clone()
                }),
            ));
            if let Some(place) = param_endpoint(cx.world, id)
                .and_then(|e| EndpointPlace::of(cx.world, e))
                .filter(|p| !p.is_cookie_root())
            {
                let mut here = place.requests();
                here.text = Some(needle);
                here.search_bodies = param.location != ParamLocation::Query;
                out.push(counted(
                    cx,
                    &here,
                    env.caps.count_cap,
                    "→ same param on this endpoint".to_owned(),
                    PivotAction::FilterHistory(here.clone()),
                ));
            }
        }
        let (_, elsewhere) = same_name_elsewhere(cx.world, id);
        out.push(Pivot::counted(
            PivotGroup::Related,
            "→ same name elsewhere",
            PivotAction::FocusNode(if cookie {
                NodeId::Cookie(name)
            } else {
                NodeId::ParamName(name)
            }),
            elsewhere,
        ));
        out
    }
}

/// A Related row, counted through the environment once it was answered.
fn counted(
    cx: &PivotCx<'_>,
    filter: &HistoryFilter,
    cap: usize,
    label: String,
    action: PivotAction,
) -> Pivot {
    match cx.count(filter, cap) {
        Some(n) => Pivot::counted(PivotGroup::Related, label, action, n),
        None => Pivot::new(PivotGroup::Related, label, action),
    }
}
