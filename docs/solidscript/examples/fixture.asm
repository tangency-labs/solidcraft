partdown 3
assembly "Index fixture" {
    use lower = part("strip.part")
    use upper = part("strip.part", pitch: 18 mm)
    joint pivot = revolute(lower.mount[0], upper.mount[0], limit: -30..30 deg, at: 0 deg)
    pose home = [pivot: 0 deg]
    check no_collisions(sweep: [])
}
