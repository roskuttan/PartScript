$fn = 96;
difference() {
    rotate_extrude() offset(r = -1) offset(delta = 1)
        polygon([[6, 0], [30, 0], [30, 3], [22, 8], [22, 12], [30, 17], [30, 20], [6, 20]]);
    translate([0, 0, 10]) rotate([90, 0, 0]) cylinder(r = 2, h = 40);
}
