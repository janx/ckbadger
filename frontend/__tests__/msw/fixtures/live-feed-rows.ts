import type { GlobalActivity } from '@/lib/api';
import { activityRead, type Written } from '@/__tests__/utils/activity-read';

/**
 * Rows of the global feed exactly as the API sent them (`GET /api/v1/activities?blockNumber=…`,
 * lane L3's fix round 3, from the live mainnet store): fixtures in the live shape, every field the
 * route writes, so a test draws what a reader is shown; each through the checker (`activityRead`).
 */

/** Block 13,999,791: one UTXOSwap intent submitted twice, alike (two `add_liquidity_submitted`). */
export const liveUtxoswapPair = activityRead({
  txHash: '0xa0e3e2b4c20f380864e69dd5b1a9e4c1833140a993ccdbac909fa4eefc5ba3a8',
  blockNumber: 13999791,
  txIndex: 1,
  timestamp: '1726017940449',
  isCellbase: false,
  value: '48973037976',
  protocolActions: [
    {
      protocol: 'utxoswap',
      protocolName: 'UTXOSwap',
      action: 'add_liquidity_submitted',
      metadata: {
        desiredX: '373037976',
        desiredY: '1000000000',
        intentType: 'AddLiquidity',
        minX: '371172786',
        minY: '995000000',
        poolTypeHash: '0x8ebc93b0a192682d02b2cbcaea8ac56cf9e04d17',
      },
    },
    {
      protocol: 'utxoswap',
      protocolName: 'UTXOSwap',
      action: 'add_liquidity_submitted',
      metadata: {
        desiredX: '373037976',
        desiredY: '1000000000',
        intentType: 'AddLiquidity',
        minX: '371172786',
        minY: '995000000',
        poolTypeHash: '0x8ebc93b0a192682d02b2cbcaea8ac56cf9e04d17',
      },
    },
  ],
  typeCalls: [],
  lockCalls: [
    {
      lockCodeHash: '0x3547c9aa563804e47ba3ebd37e6012e447c91a238f7aa71b1a75319f11df060e',
      lockHashType: 'type',
      lockArgs:
        '0xac8f5d0d7d3f7e8cf562926165191017a31111f38ebc93b0a192682d02b2cbcaea8ac56cf9e04d170000000000000000000000000000000001981b3c16000000000000000000000000b2a51f1600000000000000000000000000ca9a3b000000000000000000000000c07e4e3b000000000000000000000000',
      scriptHash: '0xfcb34c66271f1c7404221a8d55a0e252db7609aacae0a769a2ed00f66940db2b',
      lockScriptName: 'UTXOSwap Intent Lock',
      lockScriptNameBy: null,
      decoded: {
        desiredX: '373037976',
        desiredY: '1000000000',
        intentType: 'AddLiquidity',
        minX: '371172786',
        minY: '995000000',
        poolTypeHash: '0x8ebc93b0a192682d02b2cbcaea8ac56cf9e04d17',
        protocol: 'utxoswap',
      },
      decodeError: null,
    },
  ],
  recognizedTypes: [
    {
      typeCodeHash: '0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95',
      typeHashType: 'data1',
      scriptName: 'xUDT',
      scriptNameBy: null,
    },
  ],
  participants: [
    {
      address:
        'ckb1qrgqep8saj8agswr30pls73hra28ry8jlnlc3ejzh3dl2ju7xxpjxqgqq8ye5jgg4p5gfplzrzy9jm43245lec9l9g6dg2d8',
      lockHash: '0xac8f5d0d7d3f7e8cf562926165191017a31111f30e1e99cf36ca00e426c999ce',
      lockHashPrefix: null,
      lockKind: 'JoyID',
      lockKindBy: null,
      roles: [],
      ckbDelta: '-48973045371',
      usedDelta: '-20700000000',
      itemDeltas: [
        {
          kind: 'token',
          typeScriptHash: '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
          delta: '-1000000000',
          symbol: 'RGB++',
          decimals: 8,
          movement: 'transfer',
        },
      ],
      tags: 401,
      sent: true,
    },
    {
      address:
        'ckb1qq650jd22cuqferm504axlnqztjy0jg6yw8h4fcmrf6nr8c3murquqdv3aws6lfl06x02c5jv9j3jyqh5vg3ruuwhjfmpgvjdqks9vktet4g43tvl8sy69cqqqqqqqqqqqqqqqqqqqqqqqqqqxvpk0qkqqqqqqqqqqqqqqqqqqqt9fglzcqqqqqqqqqqqqqqqqqqqqx2ngasqqqqqqqqqqqqqqqqqqxq0e8rkqqqqqqqqqqqqqqqqqqq53nrr5',
      lockHash: '0xfcb34c66271f1c7404221a8d55a0e252db7609aacae0a769a2ed00f66940db2b',
      lockHashPrefix: null,
      lockKind: 'UTXOSwap Intent Lock',
      lockKindBy: null,
      roles: [],
      ckbDelta: '48973037976',
      usedDelta: '40500000000',
      itemDeltas: [
        {
          kind: 'token',
          typeScriptHash: '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
          delta: '1000000000',
          symbol: 'RGB++',
          decimals: 8,
          movement: 'transfer',
        },
      ],
      tags: 17,
      sent: false,
    },
  ],
  participantCount: 2,
  partyIds: [
    ['0xac8f5d0d7d3f7e8cf562926165191017a31111f3', 401],
    ['0xfcb34c66271f1c7404221a8d55a0e252db7609aa', 17],
  ],
  feePayer: null,
  items: [
    {
      kind: 'token',
      typeScriptHash: '0xb5fdb4e8ad52f5e3ed4a294c01ca99f7811b06baef2e7fce5b7d4ebbf006717d',
      symbol: 'RGB++',
      decimals: 8,
      movement: 'transfer',
      amount: '1000000000',
      parties: 2,
    },
  ],
} as unknown as Written<GlobalActivity>);

/** Block 15,961,413: three `.bit` registrations (`confirm_proposal`), seven parties, five drawn. */
export const liveDotbitRegistrations = activityRead({
  txHash: '0x65c27282d99e2408988ef361467c1dd0d8f474f6f4c91ca052c176ae3a06b5ae',
  blockNumber: 15961413,
  txIndex: 3,
  timestamp: '1745165488907',
  isCellbase: false,
  value: '75900000000',
  protocolActions: [
    {
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'confirm_proposal',
      metadata: {
        accountId: '0x35437f870e615ecf0306ad06871332a119bd5435',
      },
    },
    {
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'confirm_proposal',
      metadata: {
        accountId: '0x3d0897acf0914630de9bec79c6e7492438965cf1',
      },
    },
    {
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'confirm_proposal',
      metadata: {
        accountId: '0x4065e35d3173e904f9d354e955e9b139b8b4be10',
      },
    },
  ],
  typeCalls: [
    {
      typeCodeHash: '0x18ab87147e8e81000ab1b9f319a5784d4c7b6c98a9cec97d738a5c11f69e7254',
      typeHashType: 'type',
      typeArgs: '0x',
      scriptHash: '0x487848f3853217d84e8e23be87e9e64c0a5cf9b7492190906f196df1c6513a95',
      scriptName: null,
      scriptNameBy: null,
    },
    {
      typeCodeHash: '0x6127a41ad0549e8574a25b4d87a7414f1e20579306c943c53ffe7d03f3859bbe',
      typeHashType: 'type',
      typeArgs: '0x',
      scriptHash: '0x695cd0d255948b3e1497f5cf6fd14f0526ac0183245a155c09e0b33d2c80e4b3',
      scriptName: null,
      scriptNameBy: null,
    },
    {
      typeCodeHash: '0x6c1d69a358954fc471a2ffa82a98aed5a4912e6002a5e761524f2304ab53bf39',
      typeHashType: 'type',
      typeArgs: '0x',
      scriptHash: '0x5e38eb4a1723ebe9569648a3198d86bd868c698c7c29d742d422f6fd36c4c277',
      scriptName: '.bit Income Cell',
      scriptNameBy: null,
    },
  ],
  lockCalls: [
    {
      lockCodeHash: '0x303ead37be5eebfcf3504847155538cb623a26f237609df24bd296750c123078',
      lockHashType: 'type',
      lockArgs: '0x',
      scriptHash: '0xa9d746b1266e9937012c35a4471963fc04b6ad20d2c897bd987c46a03e6f3e07',
      lockScriptName: '.bit Lock',
      lockScriptNameBy: 'type',
      decoded: null,
      decodeError: null,
    },
    {
      lockCodeHash: '0x9376c3b5811942960a846691e16e477cf43d7c7fa654067c9948dfcd09a32137',
      lockHashType: 'type',
      lockArgs:
        '0x050451ce86edca8639b5f87fef2096d56d30bafa7c050451ce86edca8639b5f87fef2096d56d30bafa7c',
      scriptHash: '0xe108e3f9aa304cbc5d8b0b259ce678904ef3cde2daa9c36423ae430b0b69997e',
      lockScriptName: '.bit Lock',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
    {
      lockCodeHash: '0x9376c3b5811942960a846691e16e477cf43d7c7fa654067c9948dfcd09a32137',
      lockHashType: 'type',
      lockArgs:
        '0x05471862fc58e7cf2346c2a2929899b0184d40e27905471862fc58e7cf2346c2a2929899b0184d40e279',
      scriptHash: '0x4dff43c0e56bcaf8cec38036429cfbc579d43eef2e501c3a06360927829d3f66',
      lockScriptName: '.bit Lock',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
    {
      lockCodeHash: '0x9376c3b5811942960a846691e16e477cf43d7c7fa654067c9948dfcd09a32137',
      lockHashType: 'type',
      lockArgs:
        '0x055208bff34e8fe3bed35de42ecd496dc97ce0a166055208bff34e8fe3bed35de42ecd496dc97ce0a166',
      scriptHash: '0xd3736acfab05e6598d7f6ad5dce750ec50acd229243f8a7ae69983836cac422a',
      lockScriptName: '.bit Lock',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
    {
      lockCodeHash: '0x9376c3b5811942960a846691e16e477cf43d7c7fa654067c9948dfcd09a32137',
      lockHashType: 'type',
      lockArgs:
        '0x05a2fd8451cb00dc01339a097e2a6b5e1d61d6488805a2fd8451cb00dc01339a097e2a6b5e1d61d64888',
      scriptHash: '0xeec627736bf11751a03f1badcb283e3cc200494815d9ba642f5ed3ec111aa6f4',
      lockScriptName: '.bit Lock',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
  ],
  recognizedTypes: [
    {
      typeCodeHash: '0x4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918',
      typeHashType: 'type',
      scriptName: '.bit Account',
      scriptNameBy: null,
    },
  ],
  participants: [
    {
      address:
        'ckb1qzfhdsa4syv599s2s3nfrctwga70g0tu07n9gpnun9ydlngf5vsnwqg9guvx9lzcul8jx3kz52ff3xdsrpx5pcneq4r3schutrnu7g6xc23f9xyekqvy6s8z0yrn8lal',
      lockHash: '0x4dff43c0e56bcaf8cec38036429cfbc579d43eef2e501c3a06360927829d3f66',
      lockHashPrefix: null,
      lockKind: '.bit Lock',
      lockKindBy: null,
      roles: [],
      ckbDelta: '0',
      usedDelta: '0',
      itemDeltas: [],
      tags: 464,
      sent: true,
    },
    {
      address:
        'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqfc5kszzn9mc2zycl58v8jjrk9zhmr97cg3ndvfs',
      lockHash: '0x5455ae23120fb3c52b57f3a4581e31074b0d49e5e8fdc56c6160dfed3a200853',
      lockHashPrefix: null,
      lockKind: 'Default Lock',
      lockKindBy: null,
      roles: [],
      ckbDelta: '-500000',
      usedDelta: '0',
      itemDeltas: [],
      tags: 400,
      sent: true,
    },
    {
      address:
        'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqv3zjwlrxn8vk53c4d9a8ksecf9rj86mfsv8t4pc',
      lockHash: '0x81ac55166ca8ad72986c8d81ba3ad54e67ae54ce5018e692100e28baf7c21289',
      lockHashPrefix: null,
      lockKind: 'Default Lock',
      lockKindBy: null,
      roles: [],
      ckbDelta: '10600000000',
      usedDelta: '6100000000',
      itemDeltas: [],
      tags: 16,
      sent: false,
    },
    {
      address: 'ckb1qqcratfhhe0whl8n2pyyw9248r9kyw3x7gmkp80jf0ffvagvzgc8sqgdzm4fw',
      lockHash: '0xa9d746b1266e9937012c35a4471963fc04b6ad20d2c897bd987c46a03e6f3e07',
      lockHashPrefix: null,
      lockKind: '.bit Lock',
      lockKindBy: 'type',
      roles: [],
      ckbDelta: '-75900000000',
      usedDelta: '-37800000000',
      itemDeltas: [],
      tags: 464,
      sent: true,
    },
    {
      address:
        'ckb1qzfhdsa4syv599s2s3nfrctwga70g0tu07n9gpnun9ydlngf5vsnwqg92gytlu6w3l3ma56aushv6jtde97wpgtxq4fq30lnf68780knthjzan2fdhyhec9pvcx4j9ft',
      lockHash: '0xd3736acfab05e6598d7f6ad5dce750ec50acd229243f8a7ae69983836cac422a',
      lockHashPrefix: null,
      lockKind: '.bit Lock',
      lockKindBy: null,
      roles: [],
      ckbDelta: '65300000000',
      usedDelta: '62000000000',
      itemDeltas: [
        {
          kind: 'identity',
          identityId: '0x35437f870e615ecf0306ad06871332a119bd5435',
          delta: 1,
          standard: 'dotbit',
          name: 'jiangsu.bit',
          movement: 'mint',
        },
        {
          kind: 'identity',
          identityId: '0x3d0897acf0914630de9bec79c6e7492438965cf1',
          delta: 1,
          standard: 'dotbit',
          name: 'yunnan.bit',
          movement: 'mint',
        },
        {
          kind: 'identity',
          identityId: '0x4065e35d3173e904f9d354e955e9b139b8b4be10',
          delta: 1,
          standard: 'dotbit',
          name: 'wenzhou.bit',
          movement: 'mint',
        },
      ],
      tags: 20,
      sent: false,
    },
  ],
  participantCount: 7,
  partyIds: [
    ['0x4dff43c0e56bcaf8cec38036429cfbc579d43eef', 464],
    ['0x5455ae23120fb3c52b57f3a4581e31074b0d49e5', 400],
    ['0x81ac55166ca8ad72986c8d81ba3ad54e67ae54ce', 16],
    ['0xa9d746b1266e9937012c35a4471963fc04b6ad20', 464],
    ['0xd3736acfab05e6598d7f6ad5dce750ec50acd229', 20],
    ['0xe108e3f9aa304cbc5d8b0b259ce678904ef3cde2', 464],
    ['0xeec627736bf11751a03f1badcb283e3cc2004948', 464],
  ],
  feePayer: null,
  items: [
    {
      kind: 'identity',
      identityId: '0x35437f870e615ecf0306ad06871332a119bd5435',
      standard: 'dotbit',
      name: 'jiangsu.bit',
      movement: 'mint',
      parties: 1,
    },
    {
      kind: 'identity',
      identityId: '0x3d0897acf0914630de9bec79c6e7492438965cf1',
      standard: 'dotbit',
      name: 'yunnan.bit',
      movement: 'mint',
      parties: 1,
    },
    {
      kind: 'identity',
      identityId: '0x4065e35d3173e904f9d354e955e9b139b8b4be10',
      standard: 'dotbit',
      name: 'wenzhou.bit',
      movement: 'mint',
      parties: 1,
    },
  ],
} as unknown as Written<GlobalActivity>);

/**
 * Block 14,729,171: two Nervos DAO deposits of one amount by one owner (the iCKB Logic lock), each
 * action's `lockHash` its owner's, hex without the prefix, as the indexer writes it.
 */
export const liveDaoDepositPair = activityRead({
  txHash: '0xe39e50c1c9cc31e0d8054f200025507f849c6d24f23df5e23b1591b3a316fbc6',
  blockNumber: 14729171,
  txIndex: 4,
  timestamp: '1733192978717',
  isCellbase: false,
  value: '30019900000000',
  protocolActions: [
    {
      protocol: 'dao',
      protocolName: 'Nervos DAO',
      action: 'deposit',
      metadata: {
        capacity: '11593041117426',
        lockHash: 'b73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8',
      },
    },
    {
      protocol: 'dao',
      protocolName: 'Nervos DAO',
      action: 'deposit',
      metadata: {
        capacity: '11593041117426',
        lockHash: 'b73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8',
      },
    },
  ],
  typeCalls: [
    {
      typeCodeHash: '0x2a8100ab5990fa055ab1b50891702e1e895c7bd1df6322cd725c1a6115873bd3',
      typeHashType: 'data1',
      typeArgs: '0x',
      scriptHash: '0xb73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8',
      scriptName: 'iCKB Logic',
      scriptNameBy: null,
    },
    {
      typeCodeHash: '0x49dfb6afee5cc8ac4225aeea8cb8928b150caf3cd92fea33750683c74b13254a',
      typeHashType: 'data1',
      typeArgs: '0x',
      scriptHash: '0x9bfa0dc1d09f7fb197fdc1ef18083765237b4f5ee0ce5dbb20436fe71b30e246',
      scriptName: 'UDT Limit Order',
      scriptNameBy: null,
    },
  ],
  lockCalls: [
    {
      lockCodeHash: '0x2a8100ab5990fa055ab1b50891702e1e895c7bd1df6322cd725c1a6115873bd3',
      lockHashType: 'data1',
      lockArgs: '0x',
      scriptHash: '0xb73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8',
      lockScriptName: 'iCKB Logic',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
    {
      lockCodeHash: '0x49dfb6afee5cc8ac4225aeea8cb8928b150caf3cd92fea33750683c74b13254a',
      lockHashType: 'data1',
      lockArgs: '0x',
      scriptHash: '0x9bfa0dc1d09f7fb197fdc1ef18083765237b4f5ee0ce5dbb20436fe71b30e246',
      lockScriptName: 'UDT Limit Order',
      lockScriptNameBy: null,
      decoded: null,
      decodeError: null,
    },
  ],
  recognizedTypes: [
    {
      typeCodeHash: '0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95',
      typeHashType: 'data1',
      scriptName: 'xUDT',
      scriptNameBy: null,
    },
    {
      typeCodeHash: '0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e',
      typeHashType: 'type',
      scriptName: 'Nervos DAO',
      scriptNameBy: null,
    },
  ],
  participants: [
    {
      address: 'ckb1qpyald40aewv3tzzykhw4r9cj2932r908nvjl63nw5rg836tzvj55qs0q3akl',
      lockHash: '0x9bfa0dc1d09f7fb197fdc1ef18083765237b4f5ee0ce5dbb20436fe71b30e246',
      lockHashPrefix: null,
      lockKind: 'UDT Limit Order',
      lockKindBy: null,
      roles: [],
      ckbDelta: '6833817765148',
      usedDelta: '19900000000',
      itemDeltas: [],
      tags: 80,
      sent: false,
    },
    {
      address:
        'ckb1qrgqep8saj8agswr30pls73hra28ry8jlnlc3ejzh3dl2ju7xxpjxqgqqx93mv70836yh0cp8p2gekyar25x5h3yxgkjwrcl',
      lockHash: '0xa47ef15f097e9fabc0befe7ce037fe9487b4502633ff667aae326bee4cbde87d',
      lockHashPrefix: null,
      lockKind: 'JoyID',
      lockKindBy: null,
      roles: [],
      ckbDelta: '-30019900004000',
      usedDelta: '20400000000',
      itemDeltas: [],
      tags: 464,
      sent: true,
    },
    {
      address: 'ckb1qq4gzq9ttxg05p26kx6s3yts9c0gjhrm680kxgkdwfwp5cg4suaaxqs90vtph',
      lockHash: '0xb73b6ab39d79390c6de90a09c96b290c331baf1798ed6f97aed02590929734e8',
      lockHashPrefix: null,
      lockKind: 'iCKB Logic',
      lockKindBy: null,
      roles: [],
      ckbDelta: '23186082234852',
      usedDelta: '16400000000',
      itemDeltas: [],
      tags: 24,
      sent: false,
    },
  ],
  participantCount: 3,
  partyIds: [
    ['0x9bfa0dc1d09f7fb197fdc1ef18083765237b4f5e', 80],
    ['0xa47ef15f097e9fabc0befe7ce037fe9487b45026', 464],
    ['0xb73b6ab39d79390c6de90a09c96b290c331baf17', 24],
  ],
  feePayer: null,
  items: [],
} as unknown as Written<GlobalActivity>);
