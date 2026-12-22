// Common slurs as fingerprints, so the words themselves aren't written out here: the first 16 hex digits of the SHA-256
// of "bob-mod-v1:" and the word as discord_mod.rs normal_word spells it, plurals included. Taken as they are from Bob's
// discord-mod.js; sorted, so a look-up is a binary search.

/// Always taken out.
pub const DELETE: &[&str] = &[
    "0164ddb2b55a32f3", "01a80b5e69ffc8f3", "02879b013d9f11df", "053417cc9b2c5b00", "0822cafb99f4d0fc", "08eadb0d93189d66", "09097af9fdbbbb3d", "0b0ae9f46d56ca0d",
    "0bfcb61953fb876a", "0d8921912a8ae163", "0ffea8976352fd5c", "11ded75ebc984c8b", "12ff452e1125784c", "13b22b0d09b2beaa", "14fa4a9d9f3f559d", "1726e7ae530796d4",
    "18873af723024c90", "18fd7b6082699755", "1942d995e7123793", "19fc3e1320b22c43", "1eb1005033100b5b", "1f6a12e77b7206af", "23918683b5a0458f", "267ec0b46a0a9185",
    "276a80d776f4f85e", "293e4bf07988694d", "2ada588aa6e21c12", "2b337bb93d639b05", "2b78727d5310d3f4", "2d8b12988d9bbf9d", "2e087f72305ab092", "3270ddfccbc8bcfa",
    "33490a4a273356a7", "335ae7bb6f394c14", "338dfcbf08359c0a", "376410fa84ba10a7", "3a287dafc49868a9", "3dbc8fc0a6e23d25", "3fb3b3f5de647017", "407165e5a187266f",
    "41064291058c21bd", "414a6ca79cac05f7", "4153076653cf3f4e", "41de2f227b802952", "423eba2700b27781", "4686175027c93329", "485cfc5ba8f1e95a", "4bafe7300fc9e58b",
    "4d8390921845efde", "4e5994c2133f9d6f", "4f48c436f63fc411", "505b5192bb409fea", "5502d290df834a98", "566288d499550b70", "568b7f08a718caa7", "57b12c1ffe26a74c",
    "5d88e62215e2cd5c", "6057df783753d3f1", "6876a5d9fe4e396d", "6bdfc49792cc02c8", "7048b13b5c30e4c5", "70e20844e7fb6f48", "70ed6f1c13d18ad7", "72ebf9bf73dce240",
    "7327d551e7961fd0", "753a4d7a90ab4574", "77d4d0081bd4f219", "78b0aa22c9b29fed", "7af2b357fbc65e13", "7bb1469ed4512cd2", "7cf7e7fd9a1988d6", "7d12f0eeede1c1e4",
    "7db9e7bf85be4326", "7ee661409a9cbd6c", "82dcf4ad125d11cc", "85a1220f1a64216c", "873c9009c3b2c16a", "87eb5b74fe2bc9cc", "88d9ff8fef22e6c0", "8d15e4425d7d263d",
    "8d3fc7cb520e3018", "8e0055e3a10f19eb", "901e5a4549090c0c", "964cb9786c90e5c9", "97079657a20bc1f4", "9aa72b11e665db09", "9c31a3c2d272cfb6", "9d11cb8a768c7f43",
    "9d517927d89a0a0b", "9d810d675e184f56", "9ec43070e28efa95", "9fe5fb998abe6813", "a17a89583aec424d", "a1eebbf19ff5fe1d", "a1f9b5a9d3afc6fb", "a4065e984873312e",
    "a466374d51153417", "a6ba6f2323377e32", "a8311c552ae38057", "a8cb74e92c19466f", "a9721ee3ecdb563b", "adddcb97ab497238", "aedac7e3a8955862", "af2de266f1db9e1b",
    "b4a9ae9136160baa", "b558ed3c9dad581e", "b9815cf035fe832e", "bc9e9554d728aa4c", "bcfe16d7db7c15ae", "be9bcdb282389870", "bfb3cb8f8457b8f7", "c314d1e0d77e1a12",
    "c3cdba89ba953db5", "c623f8d34cea5b1c", "c6a551c09de4e2f8", "c8b5338fdbb35ba7", "c973ac33b64b88bc", "c9bf8c637d06db7f", "cc44b0d81d03cb8a", "d12ba47898b7ea18",
    "d3eeac3ec2bb2fa9", "d628062733197849", "d6c8410f3e8acb17", "d9014405ed20cdf7", "da69b92bd6f14b39", "e4c18bb5526916f3", "e620d994b1485209", "e6cd2bd76a6d04f3",
    "ebcc85bef11ff047", "ec864640071afe43", "ee2de6b94a5ed6aa", "ee9ff0085990cf28", "eee4a2521e9f07df", "ef6487a6a66229a9", "efd6a321ff8f1316", "f55177b1cc96503c",
    "f58297e821fb6626", "f6c66abde3eff693", "f7b6eaebd0686db0", "f9f62f50c5db63ef",
];

/// Words with a harmless meaning too: flagged for the owner instead.
pub const FLAG: &[&str] = &[
    "0f77e89f9c9db47d", "111b18e0f666a799", "1a51221928f978a3", "1bb1225aa2659c2a", "1dc5f5f7dac9643e", "1efb3000ba274161", "205cabd4d1dd6fde", "26fa240b525bce0f",
    "29d265ed8c25b41b", "2ac7bde342d1581d", "2e0e159e44b852b2", "418e2f724c248d88", "44b052fffda13c05", "5d8f4404a291b953", "6556e1e085479fb8", "671731f1ed94080f",
    "6899e425aef9ca09", "6b1b1c7b198d410a", "6c6fcc620799a475", "7361d69fdfdf0f15", "780cc4fc24289aa8", "7f93dd7f021aaea8", "8b645c698e604850", "8bf905803c5ce5cf",
    "9284a08d3982021d", "9823db6900e52d32", "98c085429c9ee892", "9fb5faec0b680a1d", "a89d0af1747476d2", "aaa14324fc086d52", "b17c7db0d3f1a842", "b44d9e13eb07606c",
    "b6dda1db258462a5", "c77e3b24cef7d8b2", "c9133760bec6608f", "d125e7c90050c9bd", "d4ba4744c07b7ff9", "df78fda0a47d681e", "e139d343fda76a05", "ea4da4a088f5872f",
    "ef7d0831ae3d4a25", "f9aaa4b5091dd9a4",
];
