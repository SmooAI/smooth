import Foundation

/// A file of this repository, for the data the app's tests share with the rest of it.
enum RepoFile {
    static func url(_ path: String) -> URL {
        // AppTests → ios → smoothflow-mobile → apps → the repository.
        (0 ..< 5).reduce(URL(fileURLWithPath: #filePath)) { at, _ in at.deletingLastPathComponent() }.appendingPathComponent(path)
    }
}
