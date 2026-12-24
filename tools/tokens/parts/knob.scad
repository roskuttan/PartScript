$fn = 64;
difference() {
    hull() {
        cylinder(r = 20, h = 12);
        translate([0, 0, 12]) rotate_extrude() translate([17, 0]) circle(3);
    }
    for (i = [0:7]) rotate(45 * i) translate([22, 0, -1]) cylinder(r = 4, h = 17);
    translate([0, 0, -1]) difference() {
        cylinder(r = 3, h = 13);
        translate([2, -5, -1]) cube([3, 10, 15]);
    }
}
