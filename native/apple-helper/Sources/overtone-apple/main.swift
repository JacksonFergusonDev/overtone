// Overtone's Apple framework helper. The reusable parts live in HelperKit
// and the framework modules; this file only chooses which features Overtone
// ships. Overtone's own language-model commands will be registered here.

import Foundation
import HelperFoundationModels
import HelperKit
import HelperMusicUnderstanding

/// Bumped with Overtone's releases of the helper.
let version = "0.1.0"

let helper = Helper(
    name: "overtone-apple",
    version: version,
    features: [
        MusicUnderstandingFeature(),
        FoundationModelsFeature(),
    ]
)

exit(await helper.main())
