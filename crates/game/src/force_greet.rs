//! What a package's `ForceGreet` asks, read off its template's procedure
//! tree ([`sky_ai::greet`]).
//!
//! The vanilla templates put the rule in branch conditions (xEdit's `PACK`
//! layout): the player is within the trigger location
//! (`GetWithinPackageLocation`, run on the input that names the player)
//! and, where the package asks, detected (`GetDetected`); the actor walks
//! until it is within the "Forcegreet Distance" location (the same
//! function run on itself) and then runs `ForceGreet`. Each branch that
//! leads to a `ForceGreet` is one way to greet. A tree that asks no
//! distance (`ForceGreetFromSitting`: a jarl on his throne, a carriage's
//! driver; the Orc strongholds') has no walk to the player either: the
//! walk is the template's, not the procedure's (CK wiki "ForceGreet
//! (Procedure)"), so its actor speaks from where it waits. One with no
//! trigger condition takes the procedure's own trigger input.
//!
//! The groups about where the player is moving to and what it rides are
//! the game's to answer and are left out of the other conditions: nothing
//! rides here, and a player between spaces runs no AI.

use sky_ai::{GreetTopic, GreetWay, PackageLocation};
use sky_conditions::{Cond, Param};
use sky_records::condition::RunOn;

const GET_DETECTED: u16 = 45;
const WITHIN_PACKAGE_LOCATION: u16 = 325;
const RIDING_MOUNT: u16 = 327;
const MOVING_INTO_NEW_SPACE: u16 = 358;

/// How close an actor comes before it speaks, where the distance its tree
/// asks for is none. TODO(unverified): the value.
const DEFAULT_DISTANCE: f32 = 200.0;
/// The most `ForceGreet` procedures read of one tree (vanilla has two).
const MAX_WAYS: usize = 16;

/// One branch of a procedure tree, in record order (depth first).
pub struct Node<'a> {
    /// Composite children; 0 for a procedure.
    pub children: u32,
    pub procedure: Option<&'a str>,
    /// The data inputs (`PKC2`) a procedure reads.
    pub inputs: &'a [u8],
    /// Its conditions, the package's inputs bound.
    pub conditions: &'a [Cond],
}

/// The ways `nodes` leads to a `ForceGreet`, and the topic; None when it
/// does not, or names no topic or nowhere for the player to be.
pub fn greet_of(
    nodes: &[Node<'_>],
    location: &dyn Fn(u8) -> Option<PackageLocation>,
    topic: &dyn Fn(u8) -> Option<GreetTopic>,
) -> Option<sky_ai::Greet> {
    // (its conditions, children left) of the open composites.
    let mut open: Vec<(&[Cond], u32)> = Vec::new();
    let mut said = None;
    let mut ways = Vec::new();
    let mut read = 0;
    for node in nodes {
        while open.last().is_some_and(|o| o.1 == 0) {
            open.pop();
        }
        if let Some(o) = open.last_mut() {
            o.1 -= 1;
        }
        let Some(procedure) = node.procedure else {
            if node.children > 0 {
                open.push((node.conditions, node.children));
            }
            continue;
        };
        if !procedure.eq_ignore_ascii_case("ForceGreet") {
            continue;
        }
        if read == MAX_WAYS {
            break;
        }
        read += 1;
        let mut path: Vec<&[Cond]> = open.iter().map(|o| o.0).collect();
        path.push(node.conditions);
        said = said.or_else(|| topic(*node.inputs.first()?));
        ways.extend(way(&path, node.inputs, location));
    }
    ways.dedup();
    Some(sky_ai::Greet { topic: said?, ways }).filter(|g| !g.ways.is_empty())
}

fn way(
    path: &[&[Cond]],
    inputs: &[u8],
    location: &dyn Fn(u8) -> Option<PackageLocation>,
) -> Option<GreetWay> {
    let input = |c: &Cond| match c.params[0] {
        Param::Packdata(i) => u8::try_from(i).ok().and_then(location),
        _ => None,
    };
    let mut trigger = None;
    let mut distance = None;
    let mut detect = false;
    let mut conditions = Vec::new();
    for branch in path {
        // Each OR group: a condition flagged OR joins the next.
        for group in branch.split_inclusive(|c| !c.or) {
            let mut ours = false;
            for c in group {
                match c.function {
                    GET_DETECTED => detect = true,
                    WITHIN_PACKAGE_LOCATION if c.run_on == RunOn::PackageData => {
                        trigger = trigger.or_else(|| input(c));
                    }
                    WITHIN_PACKAGE_LOCATION => {
                        // The walk's own branch asks "not yet there" (0).
                        if c.against == sky_conditions::Against::Float(1.0) {
                            distance = distance.or_else(|| input(c));
                        }
                    }
                    RIDING_MOUNT | MOVING_INTO_NEW_SPACE => {}
                    _ => continue,
                }
                ours = true;
            }
            if !ours {
                conditions.extend_from_slice(group);
            }
        }
    }
    let trigger = trigger.or_else(|| location(*inputs.get(2)?))?;
    let near = |l: PackageLocation| Some(l.radius).filter(|r| *r > 0.0);
    Some(GreetWay {
        trigger,
        distance: distance.map(|l| near(l).unwrap_or(DEFAULT_DISTANCE)),
        detect,
        conditions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_ai::Location;
    use sky_conditions::Against;
    use sky_records::condition::Operator;

    fn cond(function: u16, input: i32, run_on: RunOn, value: f32) -> Cond {
        Cond {
            function,
            operator: Some(Operator::Equal),
            or: false,
            swap_subject_target: false,
            against: Against::Float(value),
            params: [Param::Packdata(input), Param::None],
            run_on,
            reference: None,
            param3: 0,
            link_keyword: None,
        }
    }

    fn composite(children: u32, conditions: &[Cond]) -> Node<'_> {
        Node {
            children,
            procedure: None,
            inputs: &[],
            conditions,
        }
    }

    fn leaf<'a>(name: &'a str, inputs: &'a [u8], conditions: &'a [Cond]) -> Node<'a> {
        Node {
            children: 0,
            procedure: Some(name),
            inputs,
            conditions,
        }
    }

    fn at(radius: f32) -> PackageLocation {
        PackageLocation {
            place: Location::NearSelf,
            radius,
        }
    }

    fn places(i: u8) -> Option<PackageLocation> {
        match i {
            62 => Some(at(500.0)),
            75 => Some(at(300.0)),
            7 => Some(at(1024.0)),
            _ => None,
        }
    }

    fn hello(_: u8) -> Option<GreetTopic> {
        Some(GreetTopic::Subtype(*b"HELO"))
    }

    /// The vanilla template's shape: a way that needs detection and one
    /// for packages that do not, each with its trigger and distance.
    #[test]
    fn each_branch_to_a_forcegreet_is_a_way() {
        let seen = [
            cond(GET_DETECTED, 17, RunOn::Subject, 1.0),
            cond(WITHIN_PACKAGE_LOCATION, 62, RunOn::PackageData, 1.0),
        ];
        let mut horse = cond(RIDING_MOUNT, 0, RunOn::Reference, 0.0);
        horse.or = true;
        let unseen = [
            cond(612, 79, RunOn::Subject, 0.0),
            cond(WITHIN_PACKAGE_LOCATION, 62, RunOn::PackageData, 1.0),
            horse,
            cond(612, 81, RunOn::Subject, 1.0),
        ];
        let close = [cond(WITHIN_PACKAGE_LOCATION, 75, RunOn::Subject, 1.0)];
        let nodes = [
            composite(3, &[]),
            composite(1, &seen),
            leaf("ForceGreet", &[3, 22, 22], &close),
            composite(1, &unseen),
            leaf("ForceGreet", &[3, 22, 22], &close),
            leaf("Sandbox", &[], &[]),
        ];
        let greet = greet_of(&nodes, &places, &hello).expect("greets");
        assert_eq!(greet.ways.len(), 2);
        let [first, second] = &greet.ways[..] else {
            panic!("two ways");
        };
        assert!(first.detect && !second.detect);
        assert_eq!((first.trigger, first.distance), (at(500.0), Some(300.0)));
        assert!(first.conditions.is_empty());
        // Only the package's own switch is left to ask.
        assert_eq!(second.conditions, vec![unseen[0].clone()]);
    }

    /// The Orc guards' tree: no location conditions, the procedure's own
    /// trigger input.
    #[test]
    fn a_tree_without_location_conditions_takes_the_procedure_s_inputs() {
        let quest = [cond(59, 0, RunOn::Subject, 0.0)];
        let nodes = [composite(1, &[]), leaf("ForceGreet", &[5, 6, 7], &quest)];
        let greet = greet_of(&nodes, &places, &hello).expect("greets");
        assert_eq!(greet.ways[0].trigger, at(1024.0));
        assert_eq!(greet.ways[0].distance, None, "it speaks from its post");
        assert_eq!(greet.ways[0].conditions, quest.to_vec());
    }

    /// `ForceGreetFromSitting`: a trigger, no distance, no walk.
    #[test]
    fn one_that_greets_from_its_seat_does_not_walk() {
        let within = [cond(WITHIN_PACKAGE_LOCATION, 62, RunOn::PackageData, 1.0)];
        let nodes = [
            composite(2, &[]),
            composite(1, &within),
            leaf("ForceGreet", &[7, 22, 22], &[]),
            leaf("Sit", &[80], &[]),
        ];
        let greet = greet_of(&nodes, &places, &hello).expect("greets");
        assert_eq!(greet.ways.len(), 1);
        assert_eq!(
            (greet.ways[0].trigger, greet.ways[0].distance),
            (at(500.0), None)
        );
    }

    /// A tree nested as deep as a record allows, each level greeting.
    #[test]
    fn a_hostile_tree_is_read_in_bounds() {
        let within = [cond(WITHIN_PACKAGE_LOCATION, 62, RunOn::PackageData, 1.0)];
        let nodes: Vec<_> = (0..200_000)
            .map(|i| match i % 2 {
                0 => composite(2, &within),
                _ => leaf("ForceGreet", &[7, 22, 22], &[]),
            })
            .collect();
        let greet = greet_of(&nodes, &places, &hello).expect("greets");
        assert!(greet.ways.len() <= MAX_WAYS);
    }

    #[test]
    fn nothing_greets_without_a_topic_a_trigger_or_a_forcegreet() {
        let nodes = [leaf("Travel", &[62], &[])];
        assert_eq!(greet_of(&nodes, &places, &hello), None);
        let nodes = [leaf("ForceGreet", &[], &[])];
        assert_eq!(greet_of(&nodes, &places, &hello), None);
        let nodes = [leaf("ForceGreet", &[3, 9, 9], &[])];
        assert_eq!(greet_of(&nodes, &places, &hello), None);
    }
}
