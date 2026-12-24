$fn = 64;
difference() {
    hull() for (x = [-35, 35], y = [-25, 25]) translate([x, y, 0]) {
        cylinder(r = 5, h = 9);
        cylinder(r = 4, h = 10);
    }
    for (x = [-30, 30], y = [-20, 20]) translate([x, y, -1]) {
        cylinder(d = 6.6, h = 12);
        translate([0, 0, 5]) cylinder(d = 11, h = 7);
    }
}
