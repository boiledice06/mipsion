# Batch 84 — Typed IPC / Store 계약

승인된 Batch 84 범위의 구현 계약이다. 최종 PASS 판정과 정확한 SHA·표본·플랫폼 결과는 D-25 QA 및 검증 archive에서 확인한다. Core 공개 API, root manifest/lockfile, CLI, ISA encoding 및 외부 의존성 0을 보존한다. 새 runtime 의존성은 없다.

## 소유권과 실행

Rust의 단일 `HistorySessionOwner`·Worker·History가 권위 있는 상태를 소유한다. 문서별 frontend는 이 세션을 만들거나 대체하지 않는다. 고정 adapter 5개(dispatch, assembly, egress, Pause, lifecycle)에 각 2 MiB stack을 요청한다. 기존 Worker/ingestor와 Tauri runtime은 별도다. 요청별 blocking thread를 만들지 않는다. ordinary 완료를 기다리는 Tauri async task 대신 bounded Channel reply를 사용하며 priority future는 각 전용 slot 하나에 묶인다.

Egress는 실제 작업이나 frame을 전송한 뒤 즉시 다음 bounded 작업을 처리한다. 데이터·credit·reply가 없을 때만 Condvar의 bounded idle poll을 사용한다. notification이나 timer 만료는 delivery receipt나 cleanup 증거가 아니다.

## Production interface와 schema

선택된 Workbench capability는 `studio_connect`, `studio_call`, `studio_priority`, `studio_ack` 네 개뿐이다. 일반 action은 snapshot/capabilities, assemble, Load, Run, Instruction/Cycle Step, Reset, breakpoints, inspect, History range(동일 first/last로 exact), bounds/generation, assembly cancel, metrics이다. Priority는 Pause/Shutdown, subscribe/resync/dispose, ingestion recovery, native recovery, close이다. raw memory writer, CPU seed, filesystem/shell/network 및 probe fixture 명령은 노출하지 않는다.

Permission 정의는 fresh checkout에서도 동일하게 생성한다. 등록 handler와 선택 capability는 production/probe로 분리한다. 정의 파일에 dormant 명령 이름이 있는 것은 권한 부여가 아니다. Probe feature의 native main은 기존 두 handler만 등록하고 해당 configuration의 probe capability만 선택한다. CSP와 dependency pin은 보존한다.

Schema 1은 Studio DTO를 사용한다. Core에 Serde를 추가하지 않는다. source에서 명시적으로 지정한 55개 public 형태를 dev generator로 mirror하며 schema/TS/goldens를 함께 검증한다. 이것은 runtime assembler parser가 아니다. 모든 u64 identity/counter는 canonical decimal string이고 숫자 연산에는 BigInt를 쓴다. u32는 정확한 JS Number 범위다. optional null, guest exception variant/payload, engine, dynamic identity, session/generation/loaded revision과 History watermarks를 보존한다.

입력은 borrowed Tauri Value에서 크기·중첩·배열·schema를 먼저 검증한다. SDK도 전송 전에 검증한다. Tauri/Serde가 그 전에 만든 raw body/Value 할당은 post-parse admission 한도로 제한했다고 주장하지 않는다. request ID는 순서 지정자가 아니라 중복 방지 identity다. 동시 IPC의 재정렬을 허용하는 고정 64-bit window를 쓰며 중복과 만료를 구분한다. 실행 순서는 실제 native/Worker admission의 선형화 순서다. Pause fence 이전의 미실행 mutating 요청은 취소된다.

## Credit와 delivery

| 자원 | 전역 상한 |
|---|---|
| Frame | 4개, 각각 전체 UTF-8 JSON envelope 256 KiB 이하, records 64개 이하 |
| Ordinary reply | pending 및 미수신 terminal 합계 16개, 각각 256 KiB 이하 |
| History range/exact reply | ordinary 16개 안에서 추가로 2개 이하 |
| Priority | Pause/Shutdown/ACK/resync-dispose 각각 1개, 각각 8 KiB 이하 |
| DTO conversion | serial egress, 중첩 collection의 actual allocated capacity 합계 512 KiB 이하 |

모든 publication은 직렬화 전에 credit을 예약한다. active/retired/quarantined slot 모두 전역 한도에 포함한다. 일반 admission의 작은 handle 응답도 그 ordinary slot 수명 안에 있으며 terminal receipt까지 반환하지 않는다. 거부 응답도 제한된 ordinary slot을 예약한다. 거부 credit마저 없으면 새 native body를 만들지 않고 fail closed한다.

Receipt는 token/document/epoch/sequence/actual bytes를 확인한다. Frame ACK는 같은 epoch에서 순서를 보존하고 한 번만 해제한다. duplicate는 idempotent, 미래·잘못된 byte·순서 오류는 거부한다. 문서가 오래된 ACK는 새 문서 credit을 해제하지 않는다. 정상적인 오래된 epoch receipt는 실제 delivery를 정산하되 Store live state에 적용하지 않는다. 새 epoch는 이전 native resource 해제 증거가 아니다.

ACK 응답 자신의 slot은 다음 ACK의 `previous`로 정산한다. idle 때는 ACK slot 하나가 남으며 ACK-of-ACK loop를 만들지 않는다. SDK의 ordinary/priority Promise 완료는 해당 응답의 receipt 정산 뒤다. 이에 따라 연속 control 호출의 credit race를 retry/sleep으로 숨기지 않는다. Store apply/명시적 discard 뒤 ACK하며 renderer/RAF 완료를 기다리지 않는다.

새 문서의 caller-initiated Resync는 idempotent `StudioClient.start()` 완료 Promise를 기다린다. Store의 connected 표시는 초기 Subscribe의 receipt 정산 완료보다 먼저 관측될 수 있으며 control slot 해제 증거가 아니다. 재생성 harness도 같은 시작 완료 장벽을 사용한다.

History QueryLease → bounded DTO → lease drop → bounded JSON → native send 순서다. ACK까지 lease/DTO/재전송 body를 보존하지 않는다. 64개가 byte 한도를 넘으면 실제 보낸 prefix만 남기고 마지막 transmitted sequence까지 cursor를 전진한다. 단일 record도 못 들어가면 `SingleRecordTooLarge`가 명시된다. send cursor와 마지막 ACK prefix는 별개다.

## Cutover와 Store

좁은 crate-private History snapshot helper는 store→pending→ingress 순서로 current status, retained bounds, 최대128 generation, expired watermark, committed/producer order 및 History revision을 함께 캡처한다. snapshot은 관측을 암묵적으로 적용하지 않는다. explicit start cursor의 marker→records 순서로 backfill/follow한다. Generation frame에는 실제 첫 cursor를 포함한다. zero-observation generation도 marker로 전달한다. eviction/expired metadata/gap은 구분하고 resync는 machine을 reset/rewind/resume하지 않는다. 구 epoch의 늦은 gap 완료는 새 stream을 닫거나 전진시키지 못한다.

TypeScript Store는 Svelte를 import하지 않는다. backend snapshot의 실제 capability를 사용하고 frontend에서 simulator 정책을 재구현하지 않는다. session/document/request/generation/epoch/statusRevision으로 stale live update를 거부하며 유효한 old-generation record는 원래 key로 보존한다. historical selection cursor는 stream cursor와 별개이고 최신 query 선택만 갱신한다. Rust query가 제공한 gap/availability와 producer watermarks를 보존한다. cache miss를 확정 eviction으로 추론하지 않는다.

Cache는 min(32 MiB canonical record JSON bytes, 8192 records), generation metadata128, unique subscriber32, error64×최대4 KiB, request16 및 History response2다. 반환 snapshot/중첩 record는 frozen이며 내부 Map/Set을 노출하지 않는다. 초기 subscriber 예외는 등록을 되돌리고 disposer는 idempotent다. caller가 이미 받은 결과를 별도로 보존·복제한 메모리는 외부 소유이며 Store나 Rust History retention으로 위장하지 않는다.

한 observations batch의 live prefix와 cache는 한 번에 발행한다. 모듈이 깊게 동결한 값은 WeakSet으로 확인하여 큰 frozen 배열을 반복 검사하지 않는다. 약한 참조는 이전 snapshot을 소유하지 않으며 allocator/GC bookkeeping은 logical JSON cache와 별도다. 외부에서 얕게 동결한 root도 중첩 값을 동결한다. timeout 상향이나 workload 축소로 B3 검증을 대체하지 않는다.

## Assembly / single-use artifact

UTF-8 source256 KiB, serialized request2 MiB, active/queued assembly1, diagnostic4 KiB+truncated flag다. 새 assembly가 수락되면 이전 unloaded artifact를 먼저 invalidation/drop한다. Load candidate가 실제 admission된 동안 새 assembly를 거부하여 추가 image/metadata replacement가 겹치지 않게 한다.

Server artifact 하나는 image actual capacity16 MiB 이하와 Core metadata64 MiB allowance를 가진다. symbols/source는 완료 뒤 보존하지 않는다. artifact identity/source revision/config/session/generation을 검증하며 **실제 Worker Load admission 성공**에서만 소비한다. admission 전 거부는 원래 owned payload를 반환·복원한다. admitted Load의 recoverable failure/cancellation도 consumed=true이고 이전 유효 machine/generation을 보존한다. 응답은 consumption을 명시한다. native handshake에는 artifact identity와 최근16 Load disposition 및 journal expiry가 있어 unknown-delivery 이후에도 실제 admission 사실과 만료를 구분한다.

Core assembler는 layout256 MiB까지의 임시 image를 만들 수 있다. 이것을 16 MiB 사전 할당 ceiling으로 주장하지 않는다. oversized result/image/metadata는 즉시 drop한다. parser/layout/symbol/source 비용, image 임시 capacity, metadata allowance, allocator overhead와 전체 RSS를 구분한다. Core private metadata capacity나 phase별 parser peak를 측정한 것처럼 보고하지 않는다. 기존 Core infallible allocation/OOM 한계는 보존한다. 주소·word 일치는 future source provenance의 필요조건이며 loaded revision identity를 대체하지 않는다.

## Native lifecycle

reload/unknown delivery 시 publisher fence와 Pause를 완료한다. token을 quarantine하고 pending 작업을 정산하며 in-flight publisher/임시 Channel clone이 끝난 뒤 원래 Channel을 drop한다. 실제 native Destroyed event, window/webview manager 부재 및 pinned Tauri2.12.7의 `on_window_close` pending-body purge 경로를 함께 확인해야 credit을 회수한다. timeout/reload/channel dispose/send success만으로 회수하지 않는다. proof 실패 시 새 view를 반복 생성하지 않고 fail closed한다.

검증 뒤 unique `workbench-<document>` label로 같은 packaged URI를 연다. 기존 Rust 세션·machine·History·generation·기록 identity를 유지하고 자동 Run하지 않는다. 오래된 resolver/publisher는 active label/document fence 때문에 새 view에 전송하지 못한다. 지연된 last-window exit notification은 새 view 종료 요청으로 해석하지 않는다. 실제 사용자 close는 별도의 CloseRequested 경로다.

Shutdown은 ordinary reply/observation 소비와 무관한 작은 응답 lane을 쓴다. 이미 수락된 terminal reply는 정산되거나 actual document destruction으로 명시적으로 invalidation되며 credit을 임의로 반환하지 않는다. History final drain 실패는 보고하고 pending/source를 보존하며 normal close를 veto한다. recovery API는 user pause를 풀지 않는다. Tauri `run_return`을 사용하여 native event loop 종료 뒤 adapter5개 join과 Worker Closed를 기록한 후 process를 종료한다. 실패 정리를 위한 emergency kill은 graceful PASS 근거가 아니다.

## 메모리 해석과 검증

Native pending bodies는 최대 4 frame+16 reply+4 control의 credit 안에 있다. SDK Channel의 out-of-order decoded ordinary reply도 포함하므로 4-frame bytes만을 전체 frontend 비용으로 보고하지 않는다. 최대5 MiB ordinary/frame wire-equivalent에 control, UTF-16 serialization/validation copies, decoded object, Store cache, caller-owned output 및 allocator/GC 비용을 별도로 계상한다. DTO512 KiB 외에 History lease budget, inline DTO/stack, JSON256 KiB scratch가 있다. JSON buffer 재할당의 old+new transient peak와 provider 내부 copies도 별도다.

이 수치는 총 process memory ceiling이 아니다. Windows의 실제 renderer heap 계측, Rust host RSS 및 logical capacities를 분리한다. WebKit/JSC heap endpoint가 없으면 NOT TESTED다. Linux Xvfb/native WebKit smoke는 물리 GPU 검증이 아니다.

재현: `npm run test:ipc`, Rust1.91.0 locked Debug/Release/fmt/Clippy/tree, `ipc_serialization_benchmark`+`tools/measure_ipc.py`, production `test:typed-ipc`/`test:ipc-performance`, 기존 Workbench/probe CI를 사용한다. 기술 fixture는 tests/examples에만 있고 정상 launch는 실제 Empty session이다. 최종 evidence는 동일 SHA의 Windows/native Ubuntu production CI, offline networking proof, runtime/screenshots/raw CSV/JSON, native lifecycle/heap/capacity 결과를 함께 보존한다. Batch85 이후 UI/Monaco/Timeline/시각화는 구현하지 않는다.

## Batch85 bounded Source Map query

기존 schemaVersion1 action/output 형태와 credit·delivery·artifact 계약은 보존한다.
Batch85의 요청에 따라 `sourceMapping { loadedRevision, address, word }` action과
동명의 output을 추가한다. 기존 클라이언트가 요청하지 않는 추가 variant이며 기존
메시지의 필드나 의미는 바꾸지 않는다. 고정 크기 Worker read-only command로 전달하고
ordinary reply slot을 사용한다. 새 queue, 별도 credit, metadata 복사 또는 resource
상한 변경은 없다. 최대 반환값은 status, source/assembled identity, nullable
`[startLine,startByteColumn,endLine,endByteColumn]`, expansion index/count다.
원래 Core SourceMap의 `instruction_matching`과 statement span만 조회한다.
generation/loaded revision 불일치는 거부하며 word/address 불일치는 null span이다.
이 조회는 source text 소유권 또는 provenance를 만들어내지 않는다. UI는 별도로
실제 Load가 확인된 artifact/source와 현재 편집 revision을 대조한다.

query는 Worker machine을 진행시키거나 History를 변경하지 않으며 하나의 inline
mapping만 반환한다. Core 공개 API·source·zero dependencies, 기존 worker mutation/
admission/priority/replacement 및 transport accounting을 유지한다.

## 승인된 별도 개발 도구 lock · 2026-12-01

소유자는 tauri-driver 직접 버전2.1.0과 Rust1.91.0을 유지하는 도구 전용 lock 갱신을 승인했다. 공식 crate SHA256 `2f2e29bd6900fb718dfdc06f2e7a371d6087c085daaf83709847ef3e6b0c1953`, 별도 lock SHA256 `d54eef9907f45fc4e283aaedcccecc1284a28e684e78d76c50ecf8c11b77e013`을 검사한다. Tokio1.51.6/rustix1.1.6/socket2 0.6.3과 잠금 closure87개로 기존94개 graph의 unsoundness 공지2건을 제거했다. pin-utils0.1.0 unmaintained 공지1건은 도구 한정 기술 부채로 기록한다. 프로젝트 runtime418개 graph/manifest/lock/CSP와 분리한다. 도구2.2.0은 Rust1.92가 필요하여 선택하지 않았다. installer는 source/lock 검증과 설치 provenance만 제공하며 실제 native integration PASS는 별도 양 플랫폼 CI 증거로 확인한다.
