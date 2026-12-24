$fn = 96;
difference() {
    rotate_extrude() offset(r = -5) offset(delta = 5)
        polygon([[15, 0], [50, 0], [50, 12], [25, 12], [25, 39], [24, 40], [16, 40], [15, 39]]);
    for (i = [0:5]) rotate(60 * i) translate([38, 0, -1]) cylinder(d = 9, h = 14);
}
