$fn = 96;
difference() {
    intersection() {
        cylinder(d = 17 / cos(30), h = 8, $fn = 6);
        rotate_extrude() polygon([[0, 0], [8.8, 0], [9.8, 1], [9.8, 7], [8.8, 8], [0, 8]]);
    }
    translate([0, 0, -1]) cylinder(d = 8.5, h = 10);
    translate([0, 0, 7]) cylinder(d1 = 8.5, d2 = 10.5, h = 1);
}
