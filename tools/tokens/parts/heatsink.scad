$fn = 32;
difference() {
    union() {
        translate([-40, -30, 0]) cube([80, 60, 5]);
        for (i = [-4:4]) translate([7 * i - 1, -30, 0]) cube([2, 60, 30]);
    }
    for (x = [-36, 36], y = [-25, 25]) translate([x, y, -1]) cylinder(d = 4, h = 7);
}
