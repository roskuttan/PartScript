$fn = 64;
module pipe(r) {
    cylinder(r = r, h = 30.01);
    translate([30, 0, 30]) rotate([90, 0, 180]) rotate_extrude(angle = 90) translate([-30, 0]) circle(r);
    translate([30, 0, 60]) rotate([0, 90, 0]) cylinder(r = r, h = 50);
}
module flange() difference() {
    cylinder(r = 25, h = 6);
    for (i = [0:3]) rotate(90 * i) translate([19, 0, -1]) cylinder(d = 5, h = 8);
}
difference() {
    union() {
        pipe(12);
        flange();
        translate([74, 0, 60]) rotate([0, 90, 0]) flange();
    }
    pipe(10);
}
