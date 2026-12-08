import SoundAnalysis
let r = try SNClassifySoundRequest(classifierIdentifier: .version1)
let k = r.knownClassifications
print("total", k.count)
print(k.filter{ ["music","guitar","drum","bass","piano","synth","sing","vocal","rap","choir","techno","house","hip","reggae","dubstep","jazz","rock","electronic","disco","applause","crowd","speech"].contains(where: $0.lowercased().contains) }.joined(separator: ", "))
