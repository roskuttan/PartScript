$fn = 96;
difference() {
    rotate_extrude() offset(r = -1) offset(delta = 1)
        polygon([[0, 0], [9, 0], [10, 1], [10, 30], [15, 30], [15, 80], [10, 80], [10, 99], [9, 100], [0, 100]]);
    hull() for (z = [43, 67]) translate([12, 0, z]) rotate([0, 90, 0]) cylinder(d = 6, h = 5);
}
