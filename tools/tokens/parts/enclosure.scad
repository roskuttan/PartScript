$fn = 64;
module corners(x, y) for (i = [-x, x], j = [-y, y]) translate([i, j, 0]) children();
difference() {
    union() {
        difference() {
            hull() corners(44, 24) {
                translate([0, 0, 2]) rotate_extrude() translate([4, 0]) circle(2);
                translate([0, 0, 2]) cylinder(r = 6, h = 28);
            }
            translate([0, 0, 2]) hull() corners(44, 24) cylinder(r = 4, h = 30);
        }
        corners(42, 22) translate([0, 0, 1]) cylinder(r = 4, h = 23);
    }
    corners(42, 22) translate([0, 0, 9]) cylinder(d = 2.5, h = 16);
    translate([45, 0, 15]) rotate([0, 90, 0]) cylinder(d = 12, h = 10);
}
