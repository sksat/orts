//! The mechanisms and limit switches of one satellite, wired to the on-off lines
//! of its flight software.
//!
//! This is where names meet: a mechanism listens to an output line and moves a
//! joint, and a switch reads a joint and drives an input line. The parts in
//! [`orts::spacecraft`] know no names, and the flight software knows no parts.

use crate::sim::core::{JointState, MechanismState};
use orts::plugin::DiscreteLine;
use orts::spacecraft::{JointPosition, LimitSwitch, OneShotRamp};

/// A mechanism, the line that sets it off and the joint it moves.
#[derive(Debug, Clone)]
pub struct WiredMechanism {
    pub name: String,
    /// The output line of the flight software that triggers it.
    pub trigger_output: String,
    /// The joint it moves. No two mechanisms move the same one.
    pub joint: String,
    pub ramp: OneShotRamp,
}

/// A switch, the joint it reads and the line it drives.
#[derive(Debug, Clone)]
pub struct WiredSwitch {
    pub joint: String,
    /// The input line of the flight software it closes.
    pub input: String,
    pub switch: LimitSwitch,
}

#[derive(Debug, Clone, Default)]
pub struct JointDevices {
    mechanisms: Vec<WiredMechanism>,
    /// Each with the index of the mechanism that moves its joint.
    switches: Vec<(usize, WiredSwitch)>,
}

impl JointDevices {
    pub fn new(
        mechanisms: Vec<WiredMechanism>,
        switches: Vec<WiredSwitch>,
    ) -> Result<Self, String> {
        for (i, mechanism) in mechanisms.iter().enumerate() {
            let WiredMechanism {
                name,
                trigger_output,
                joint,
                ..
            } = mechanism;
            for (key, value) in [
                ("name", name),
                ("trigger_output", trigger_output),
                ("joint", joint),
            ] {
                if value.is_empty() {
                    return Err(format!("mechanisms[{i}]: `{key}` is empty"));
                }
            }
            if mechanisms[..i].iter().any(|m| m.name == *name) {
                return Err(format!("two mechanisms are named {name:?}"));
            }
            if let Some(other) = mechanisms[..i].iter().find(|m| m.joint == *joint) {
                return Err(format!(
                    "the mechanisms {:?} and {name:?} both move the joint {joint:?}",
                    other.name
                ));
            }
        }
        let mut wired: Vec<(usize, WiredSwitch)> = Vec::with_capacity(switches.len());
        for (i, switch) in switches.into_iter().enumerate() {
            if switch.input.is_empty() {
                return Err(format!("limit_switches[{i}]: `input` is empty"));
            }
            if wired.iter().any(|(_, s)| s.input == switch.input) {
                return Err(format!(
                    "two limit switches drive the input {:?}",
                    switch.input
                ));
            }
            let moved_by = mechanisms
                .iter()
                .position(|m| m.joint == switch.joint)
                .ok_or_else(|| {
                    format!(
                        "limit_switches[{i}]: no mechanism moves the joint {:?}",
                        switch.joint
                    )
                })?;
            wired.push((moved_by, switch));
        }
        Ok(Self {
            mechanisms,
            switches: wired,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.mechanisms.is_empty()
    }

    #[cfg(test)]
    pub fn mechanisms(&self) -> &[WiredMechanism] {
        &self.mechanisms
    }

    /// Where the joints are at `t` [s], in the order of the mechanisms that move them.
    pub fn joints_at(&self, t: f64) -> Vec<JointState> {
        self.mechanisms
            .iter()
            .map(|mechanism| {
                let JointPosition::RotationRad(rotation_rad) = mechanism.ramp.position_at(t);
                JointState {
                    name: mechanism.joint.clone(),
                    rotation_rad,
                }
            })
            .collect()
    }

    /// How the mechanisms are at `t` [s], in the order of the config.
    pub fn mechanisms_at(&self, t: f64) -> Vec<MechanismState> {
        self.mechanisms
            .iter()
            .map(|mechanism| MechanismState {
                name: mechanism.name.clone(),
                faulted: mechanism.ramp.is_faulted_at(t),
            })
            .collect()
    }

    /// What the flight software reads at `t` [s], in the order of the config.
    pub fn inputs_at(&self, t: f64) -> Vec<DiscreteLine> {
        self.switches
            .iter()
            .map(|(moved_by, wired)| {
                let joint: JointPosition = self.mechanisms[*moved_by].ramp.position_at(t);
                DiscreteLine::new(&wired.input, wired.switch.is_closed(joint))
            })
            .collect()
    }

    /// Whether every line is one that something is wired to, and comes once.
    pub fn check_outputs(&self, lines: &[DiscreteLine]) -> Result<(), String> {
        for (i, line) in lines.iter().enumerate() {
            if !self
                .mechanisms
                .iter()
                .any(|m| m.trigger_output == line.name)
            {
                return Err(format!(
                    "nothing is wired to the discrete output {:?}",
                    line.name
                ));
            }
            if lines[..i].iter().any(|l| l.name == line.name) {
                return Err(format!("the discrete output {:?} is set twice", line.name));
            }
        }
        Ok(())
    }

    /// Set the output lines at `t` [s]. Call [`Self::check_outputs`] first.
    ///
    /// A line starts out `false`, so the first `true` is the edge that triggers a
    /// mechanism. A line that goes low and high again changes nothing, as the
    /// mechanisms there are move once.
    pub fn set_outputs(&mut self, lines: &[DiscreteLine], t: f64) {
        for mechanism in &mut self.mechanisms {
            if lines
                .iter()
                .any(|line| line.value && line.name == mechanism.trigger_output)
            {
                mechanism.ramp.trigger(t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orts::spacecraft::{LimitDirection, OneShotRampSpec};

    /// 0 to 2 rad in 4 s.
    fn mechanism(name: &str, trigger_output: &str, joint: &str) -> WiredMechanism {
        WiredMechanism {
            name: name.into(),
            trigger_output: trigger_output.into(),
            joint: joint.into(),
            ramp: OneShotRamp::new(OneShotRampSpec {
                from_rad: 0.0,
                to_rad: 2.0,
                duration_s: 4.0,
                fault: None,
            })
            .unwrap(),
        }
    }

    fn switch(joint: &str, input: &str, at_rad: f64) -> WiredSwitch {
        WiredSwitch {
            joint: joint.into(),
            input: input.into(),
            switch: LimitSwitch::new(
                JointPosition::RotationRad(at_rad),
                LimitDirection::Increasing,
            )
            .unwrap(),
        }
    }

    #[test]
    fn one_line_may_release_several_mechanisms_and_a_joint_have_several_switches() {
        let mut devices = JointDevices::new(
            vec![
                mechanism("py", "release", "hinge_py"),
                mechanism("my", "release", "hinge_my"),
                mechanism("boom", "boom.release", "boom_hinge"),
            ],
            vec![
                switch("hinge_my", "my.half", 1.0),
                switch("hinge_my", "my.end", 2.0),
                switch("boom_hinge", "boom.end", 2.0),
            ],
        )
        .unwrap();
        let release = [DiscreteLine::new("release", true)];
        devices.check_outputs(&release).unwrap();
        devices.set_outputs(&release, 10.0);

        let triggered: Vec<_> = devices
            .mechanisms()
            .iter()
            .map(|m| m.ramp.triggered_at())
            .collect();
        assert_eq!(triggered, [Some(10.0), Some(10.0), None]);
        assert_eq!(
            devices.inputs_at(12.0),
            [
                DiscreteLine::new("my.half", true),
                DiscreteLine::new("my.end", false),
                DiscreteLine::new("boom.end", false),
            ]
        );
    }

    #[test]
    fn a_line_that_is_set_low_releases_nothing() {
        let mut devices =
            JointDevices::new(vec![mechanism("py", "release", "hinge")], vec![]).unwrap();
        devices.set_outputs(&[DiscreteLine::new("release", false)], 1.0);
        assert_eq!(devices.mechanisms()[0].ramp.triggered_at(), None);
    }

    #[test]
    fn an_output_nothing_is_wired_to_or_set_twice_is_refused() {
        let devices = JointDevices::new(vec![mechanism("py", "release", "hinge")], vec![]).unwrap();
        for (names, expected) in [
            (vec!["release", "relaese"], "\"relaese\""),
            (vec!["release", "release"], "twice"),
        ] {
            let lines: Vec<_> = names
                .into_iter()
                .map(|name| DiscreteLine::new(name, true))
                .collect();
            let error = devices.check_outputs(&lines).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn refuses_wiring_that_is_ambiguous_or_leads_nowhere() {
        let a = || mechanism("a", "a.release", "hinge_a");
        for (mechanisms, switches, expected) in [
            (vec![mechanism("", "o", "j")], vec![], "`name` is empty"),
            (
                vec![mechanism("a", "", "j")],
                vec![],
                "`trigger_output` is empty",
            ),
            (vec![mechanism("a", "o", "")], vec![], "`joint` is empty"),
            (
                vec![a(), mechanism("a", "o", "j")],
                vec![],
                "two mechanisms are named \"a\"",
            ),
            (
                vec![a(), mechanism("b", "o", "hinge_a")],
                vec![],
                "both move the joint \"hinge_a\"",
            ),
            (
                vec![a()],
                vec![switch("hinge_b", "i", 1.0)],
                "no mechanism moves the joint \"hinge_b\"",
            ),
            (
                vec![a()],
                vec![switch("hinge_a", "", 1.0)],
                "`input` is empty",
            ),
            (
                vec![a()],
                vec![switch("hinge_a", "i", 1.0), switch("hinge_a", "i", 2.0)],
                "drive the input \"i\"",
            ),
        ] {
            let error = JointDevices::new(mechanisms, switches).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }
}
