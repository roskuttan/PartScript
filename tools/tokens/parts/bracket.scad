$fn = 64;
difference() {
    translate([0, 15, 0]) rotate([90, 0, 0]) linear_extrude(30)
        offset(r = -4) offset(delta = 4)
            polygon([[0, 0], [50, 0], [50, 5], [5, 5], [5, 40], [0, 40]]);
    for (x = [20, 40]) translate([x, 0, -1]) cylinder(d = 5.5, h = 7);
    translate([-1, 0, 25]) rotate([0, 90, 0]) cylinder(d = 5.5, h = 7);
}
