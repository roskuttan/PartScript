$fn = 96;
difference() {
    union() {
        cylinder(r1 = 40, r2 = 10, h = 60);
        cylinder(r = 10, h = 90);
    }
    translate([0, 0, -0.01]) cylinder(r1 = 37.8, r2 = 7.8, h = 60);
    translate([0, 0, 1]) cylinder(r = 8, h = 90);
}
