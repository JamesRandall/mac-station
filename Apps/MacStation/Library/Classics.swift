import Foundation

/// MacStation's Top 25: what to look out on your shelves. It's a guide, not
/// a shop: each lights up when your own disc of it is in the library.
struct Classic: Identifiable, Hashable {
    let rank: Int
    let title: String
    let year: Int
    let developer: String
    let genre: String
    let blurb: String
    let serials: [String]
    let hue: Double
    var pad = "DualShock"
    var id: Int { rank }

    static func matching(serial: String?, title: String) -> Classic? {
        if let serial, let c = all.first(where: { $0.serials.contains(serial) }) { return c }
        let plain = { (s: String) in s.lowercased().replacingOccurrences(of: #"\(disc.*"#, with: "", options: .regularExpression).filter { $0.isLetter || $0.isNumber } }
        let t = plain(title)
        return all.first { plain($0.title) == t }
    }

    static let all: [Classic] = [
        .init(rank: 1, title: "Metal Gear Solid", year: 1998, developer: "Konami", genre: "Stealth", blurb: "Solid Snake sneaks into Shadow Moses. Cinematic, funny, and cleverer about the machine it’s running on than anything before it. Keep a memory card handy for Psycho Mantis.", serials: ["SLUS-00594", "SLUS-00776", "SLES-01370", "SLES-11370"], hue: 0.55),
        .init(rank: 2, title: "Castlevania: Symphony of the Night", year: 1997, developer: "Konami", genre: "Action adventure", blurb: "Alucard explores his father’s castle, twice. The 2D game that refused to let 3D have the generation to itself.", serials: ["SLUS-00067", "SLES-00524"], hue: 0.78),
        .init(rank: 3, title: "Final Fantasy VII", year: 1997, developer: "Square", genre: "Role-playing", blurb: "Three discs, a giant sword and the scene everybody remembers. The game that brought Japanese role-playing to the world.", serials: ["SCUS-94163", "SCUS-94164", "SCUS-94165", "SCES-00867", "SCES-10867", "SCES-20867"], hue: 0.38),
        .init(rank: 4, title: "Gran Turismo", year: 1997, developer: "Polyphony Digital", genre: "Racing", blurb: "The real driving simulator: a hundred and forty cars, licence tests, and replays that looked like television.", serials: ["SCUS-94194", "SCES-00984"], hue: 0.6),
        .init(rank: 5, title: "Resident Evil 2", year: 1998, developer: "Capcom", genre: "Survival horror", blurb: "Leon and Claire’s first day in Raccoon City, told twice over two discs, each side changing the other.", serials: ["SLUS-00421", "SLUS-00592", "SLUS-00748", "SLES-00972", "SLES-10972"], hue: 0.0),
        .init(rank: 6, title: "Tekken 3", year: 1998, developer: "Namco", genre: "Fighting", blurb: "Sixty frames a second and barely a wasted move. Still the one to settle arguments with.", serials: ["SLUS-00402", "SCES-01237"], hue: 0.04),
        .init(rank: 7, title: "Crash Bandicoot 3: Warped", year: 1998, developer: "Naughty Dog", genre: "Platform", blurb: "Crash runs through time, rides a baby T. rex and wrings more from the hardware than seems fair.", serials: ["SCUS-94244", "SCES-01420"], hue: 0.08),
        .init(rank: 8, title: "Silent Hill", year: 1999, developer: "Konami", genre: "Survival horror", blurb: "Fog, a radio that hisses, and a father looking for his daughter. It turned what the console couldn’t draw into what you’d rather not see.", serials: ["SLUS-00707", "SLES-01514"], hue: 0.1),
        .init(rank: 9, title: "Wip3out", year: 1999, developer: "Psygnosis", genre: "Racing", blurb: "Anti-gravity racing at its cleanest, dressed by The Designers Republic, with a soundtrack to match.", serials: ["SLUS-00865", "SCES-01909", "SCES-02845"], hue: 0.5),
        .init(rank: 10, title: "Spyro the Dragon", year: 1998, developer: "Insomniac Games", genre: "Platform", blurb: "Wide open worlds with no fog in sight, thanks to an engine that quietly swapped detail with distance.", serials: ["SCUS-94228", "SCES-01438"], hue: 0.75),
        .init(rank: 11, title: "Tomb Raider II", year: 1997, developer: "Core Design", genre: "Adventure", blurb: "Lara in Venice, Tibet and the wreck of the Maria Doria. And yes, you can lock the butler in the freezer.", serials: ["SLUS-00437", "SLES-00718"], hue: 0.12),
        .init(rank: 12, title: "R4: Ridge Racer Type 4", year: 1998, developer: "Namco", genre: "Racing", blurb: "One season, four teams, a yellow glow over everything and the best-dressed menus on the machine.", serials: ["SLUS-00797", "SCES-01706"], hue: 0.14),
        .init(rank: 13, title: "Vagrant Story", year: 2000, developer: "Square", genre: "Role-playing", blurb: "One man, one city and a combat system deep enough to drown in, shot like a film.", serials: ["SLUS-01040", "SLES-02754"], hue: 0.09),
        .init(rank: 14, title: "Tony Hawk’s Pro Skater 2", year: 2000, developer: "Neversoft", genre: "Sports", blurb: "The manual joined everything together, and two minutes was never enough again.", serials: ["SLUS-01066", "SLES-02908"], hue: 0.97),
        .init(rank: 15, title: "PaRappa the Rapper", year: 1996, developer: "NanaOn-Sha", genre: "Rhythm", blurb: "Kick, punch, it’s all in the mind. A paper-thin dog invents the rhythm game.", serials: ["SCUS-94183", "SCES-00743"], hue: 0.9),
        .init(rank: 16, title: "Oddworld: Abe’s Oddysee", year: 1997, developer: "Oddworld Inhabitants", genre: "Puzzle platform", blurb: "Hello. Follow me. Abe talks, sneaks and chants his friends out of the meat factory.", serials: ["SLUS-00190", "SLES-00664"], hue: 0.25),
        .init(rank: 17, title: "Ape Escape", year: 1999, developer: "Sony", genre: "Platform", blurb: "The first game to insist on the DualShock: one stick to run, the other to swing the net.", serials: ["SCUS-94423", "SCES-01564"], hue: 0.13),
        .init(rank: 18, title: "Final Fantasy Tactics", year: 1997, developer: "Square", genre: "Strategy", blurb: "Chess with chocobos, and one of the best stories the series ever told.", serials: ["SCUS-94221"], hue: 0.11, pad: "Any"),
        .init(rank: 19, title: "Legacy of Kain: Soul Reaver", year: 1999, developer: "Crystal Dynamics", genre: "Action adventure", blurb: "Raziel shifts between two worlds that melt into each other, with no loading to give the trick away.", serials: ["SLUS-00708", "SLES-01301"], hue: 0.48),
        .init(rank: 20, title: "Klonoa: Door to Phantomile", year: 1997, developer: "Namco", genre: "Platform", blurb: "A platform game on a ribbon through 3D worlds. Short, sweet, and quietly devastating.", serials: ["SLUS-00585", "SCES-00942"], hue: 0.58),
        .init(rank: 21, title: "Einhänder", year: 1997, developer: "Square", genre: "Shoot ’em up", blurb: "Square makes a shooter: one arm, stolen guns, and a camera that won’t sit still.", serials: ["SCUS-94243"], hue: 0.65, pad: "Any"),
        .init(rank: 22, title: "Driver", year: 1999, developer: "Reflections", genre: "Driving", blurb: "Seventies car chases, hubcaps and all. The car park at the start is the hardest part.", serials: ["SLUS-00842", "SLES-01816"], hue: 0.07),
        .init(rank: 23, title: "MediEvil", year: 1998, developer: "Sony Cambridge", genre: "Action adventure", blurb: "Sir Daniel Fortesque gets a second chance at being a hero, missing jaw and all.", serials: ["SCUS-94227", "SCES-00311"], hue: 0.3),
        .init(rank: 24, title: "Bishi Bashi Special", year: 1998, developer: "Konami", genre: "Party", blurb: "Dozens of three-button minigames made of pure nonsense. Bring a second controller.", serials: ["SLES-02537"], hue: 0.85, pad: "Any"),
        .init(rank: 25, title: "WipEout", year: 1995, developer: "Psygnosis", genre: "Racing", blurb: "The one that made the PlayStation look like the future: Orbital, Leftfield, and a great many walls.", serials: ["SCES-00010", "SCUS-94301"], hue: 0.53, pad: "Any"),
    ]
}
