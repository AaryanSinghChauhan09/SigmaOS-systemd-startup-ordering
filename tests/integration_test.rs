// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use systemd_startup_ordering::{parse_ordering, prerequisites};

#[test]
fn parse_ordering_and_compute_prerequisites() {
    // Arrange
    let a = parse_ordering("a.service", "[Unit]\nBefore=b.service\n");
    let b = parse_ordering("b.service", "[Unit]\nAfter=a.service\n");

    // Act
    let prereqs = prerequisites(&[a, b]);

    // Assert
    assert!(prereqs
        .get("b.service")
        .is_some_and(|s| s.contains("a.service")));
}
