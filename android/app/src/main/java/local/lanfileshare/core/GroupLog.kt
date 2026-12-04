package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import java.security.SecureRandom

/**
 * Signed device-group event log.
 *
 * group = SHA-256(root payload bytes)
 * event id = SHA-256(payload bytes)
 *
 * Validation is cryptographic first (SHA256withECDSA over the exact payload
 * bytes), then references and signer authorization. Membership is derived from
 * the merged graph: revoked identities are excluded, as are adds signed by a
 * revoked identity after its removal (not in the removal's ancestors) and the
 * descendants that only obtained authority through those adds.
 */
internal class GroupEvent(
    val payloadB64: String,
    val signatureB64: String,
    val bytes: ByteArray,
    val body: JSONObject,
    val id: String,
    val op: String,
    val bySpki: String,
    val byId: String,
    val who: String,
    val whoId: String,
    val parents: List<String>,
    val nonce: String,
) {
    val by: String get() = bySpki

    fun envelope(): JSONObject = JSONObject()
        .put("p", payloadB64)
        .put("s", signatureB64)
}

internal data class GroupMembership(
    val members: Set<String>,
    val revoked: Set<String>,
)

internal class GroupLog private constructor(
    val groupId: String,
    val eventsById: Map<String, GroupEvent>,
    val membership: GroupMembership,
    private val ancestors: Map<String, Set<String>>,
) {
    val root: GroupEvent = eventsById[groupId]
        ?: throw CoreException(ErrorCode.IO, "group root missing")

    /** Members visible after applying revocations and taint rules. */
    fun members(): Set<String> = membership.members

    fun canSwitchFrom(selfId: String): Boolean = selfId !in members() || members().size == 1

    fun needsSwitchConfirmation(selfId: String): Boolean = canSwitchFrom(selfId) && eventCount() > 1

    fun revoked(): Set<String> = membership.revoked

    fun eventCount(): Int = eventsById.size

    fun envelopeList(): List<JSONObject> = eventsById.values.sortedBy { it.id }.map(GroupEvent::envelope)

    fun envelopes(): JSONArray = JSONArray(envelopeList())

    fun append(
        identity: DeviceIdentity,
        op: String,
        who: String,
        random: SecureRandom = SecureRandom(),
    ): GroupLog {
        requireArg(op == "add" || op == "remove", ErrorCode.BAD_REQUEST, "bad op")
        requireArg(identity.id in members(), ErrorCode.FORBIDDEN, "not a member")
        when (op) {
            "add" -> {
                val spki = Crypto.unb64u(who)
                    ?: throw CoreException(ErrorCode.BAD_REQUEST, "invalid spki")
                val whoId = Crypto.idFromSpki(spki)
                requireArg(Crypto.p256PublicKey(spki) != null, ErrorCode.BAD_REQUEST, "not p256")
                requireArg(whoId !in revoked(), ErrorCode.FORBIDDEN, "identity revoked")
            }
            "remove" -> {
                requireArg(Crypto.isDeviceId(who), ErrorCode.BAD_REQUEST, "bad device id")
                requireArg(who != identity.id, ErrorCode.FORBIDDEN, "cannot remove self")
                requireArg(who in members(), ErrorCode.NOT_FOUND, "target not a member")
            }
        }
        val created = createEvent(identity, op, who, heads(), random)
        return mergeEvents(listOf(created))
    }

    /** Current DAG leaves: events not yet referenced as a parent. */
    fun heads(): List<String> {
        val referenced = HashSet<String>()
        for (event in eventsById.values) referenced.addAll(event.parents)
        return eventsById.keys.filter { it !in referenced }.sorted()
    }

    fun merge(incoming: List<JSONObject>): GroupLog {
        if (incoming.isEmpty()) return this
        val decoded = incoming.map { decodeEnvelope(it) }
        return mergeEvents(decoded)
    }

    private fun mergeEvents(decoded: List<GroupEvent>): GroupLog {
        val newRoot = decoded.firstOrNull { it.op == "root" }
        if (newRoot != null && newRoot.id != groupId) {
            throw CoreException(ErrorCode.BAD_REQUEST, "different root")
        }
        val union = LinkedHashMap(eventsById)
        for (event in decoded) {
            val existing = union[event.id]
            if (existing != null) {
                if (existing.payloadB64 != event.payloadB64 || existing.signatureB64 != event.signatureB64) {
                    throw CoreException(ErrorCode.BAD_REQUEST, "event id collision")
                }
            } else {
                union[event.id] = event
            }
        }
        if (union.size > MAX_EVENTS) throw CoreException(ErrorCode.BUSY, "too many events")
        return build(groupId, union)
    }

    companion object {
        const val MAX_EVENTS = 1024
        const val MAX_PAYLOAD = 64 * 1024
        const val MAX_PARENTS = 2048

        fun create(identity: DeviceIdentity, random: SecureRandom = SecureRandom()): GroupLog {
            val spki = Crypto.b64u(identity.spkiDer)
            val root = createEvent(identity, "root", spki, emptyList(), random)
            return build(root.id, mapOf(root.id to root))
        }

        fun fromEnvelopes(
            envelopes: List<JSONObject>,
            requireMembers: Set<String> = emptySet(),
        ): GroupLog {
            requireArg(envelopes.isNotEmpty(), ErrorCode.BAD_REQUEST, "no events")
            requireArg(envelopes.size <= MAX_EVENTS, ErrorCode.BUSY, "too many events")
            val decoded = envelopes.map { decodeEnvelope(it) }
            val roots = decoded.filter { it.op == "root" }
            requireArg(roots.size == 1, ErrorCode.BAD_REQUEST, "root count")
            val root = roots.single()
            requireArg(root.by == root.who, ErrorCode.BAD_REQUEST, "bad root")
            val map = LinkedHashMap<String, GroupEvent>()
            for (event in decoded) {
                val existing = map[event.id]
                if (existing != null) {
                    requireArg(
                        existing.payloadB64 == event.payloadB64 &&
                            existing.signatureB64 == event.signatureB64,
                        ErrorCode.BAD_REQUEST,
                    )
                } else {
                    map[event.id] = event
                }
            }
            val log = build(root.id, map)
            for (id in requireMembers) {
                requireArg(id in log.members(), ErrorCode.FORBIDDEN, "required member missing")
            }
            return log
        }

        fun decodeEnvelope(envelope: JSONObject): GroupEvent {
            val payloadB64 = strictString(envelope, "p")
            val signatureB64 = strictString(envelope, "s")
            requireArg(payloadB64.length in 1..(MAX_PAYLOAD * 2), ErrorCode.BAD_REQUEST, "payload size")
            requireArg(signatureB64.length in 1..1024, ErrorCode.BAD_REQUEST, "signature size")
            val bytes = Crypto.unb64u(payloadB64)
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "bad payload encoding")
            val signature = Crypto.unb64u(signatureB64)
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "bad signature encoding")
            requireArg(bytes.size in 1..MAX_PAYLOAD, ErrorCode.BAD_REQUEST, "payload too large")
            val body = JsonText.parseObject(bytes)
            val op = strictString(body, "op")
            val by = strictString(body, "by")
            val who = strictString(body, "who")
            val nonce = strictString(body, "nonce")
            val parentsJson = body.optJSONArray("parents")
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "parents missing")
            requireArg(parentsJson.length() <= MAX_PARENTS, ErrorCode.BAD_REQUEST, "too many parents")
            val parents = ArrayList<String>(parentsJson.length())
            for (i in 0 until parentsJson.length()) {
                val parent = parentsJson.opt(i)
                requireArg(parent is String, ErrorCode.BAD_REQUEST, "bad parent")
                parents.add(parent as String)
            }
            val bySpki = Crypto.unb64u(by)
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "bad spki")
            requireArg(Crypto.p256PublicKey(bySpki) != null, ErrorCode.BAD_REQUEST, "not p256")
            requireArg(Crypto.verify(bySpki, bytes, signature), ErrorCode.FORBIDDEN, "bad signature")
            requireArg(Crypto.unb64u(nonce)?.size == Crypto.NONCE_BYTES, ErrorCode.BAD_REQUEST, "bad nonce")
            requireArg(op in setOf("root", "add", "remove"), ErrorCode.BAD_REQUEST, "bad op")
            val whoId = when (op) {
                "remove" -> {
                    requireArg(Crypto.isDeviceId(who), ErrorCode.BAD_REQUEST, "bad target id")
                    who
                }
                else -> {
                    val whoSpki = Crypto.unb64u(who)
                        ?: throw CoreException(ErrorCode.BAD_REQUEST, "bad member spki")
                    requireArg(Crypto.p256PublicKey(whoSpki) != null, ErrorCode.BAD_REQUEST, "not p256")
                    Crypto.idFromSpki(whoSpki)
                }
            }
            return GroupEvent(
                payloadB64 = payloadB64,
                signatureB64 = signatureB64,
                bytes = bytes,
                body = body,
                id = Crypto.sha256Hex(bytes),
                op = op,
                bySpki = by,
                byId = Crypto.idFromSpki(bySpki),
                who = who,
                whoId = whoId,
                parents = parents,
                nonce = nonce,
            )
        }

        private fun createEvent(
            identity: DeviceIdentity,
            op: String,
            who: String,
            parents: List<String>,
            random: SecureRandom,
        ): GroupEvent {
            val body = JSONObject()
                .put("op", op)
                .put("by", Crypto.b64u(identity.spkiDer))
                .put("who", who)
                .put("parents", JSONArray(parents))
                .put("nonce", Crypto.nonce(random))
            val bytes = body.toString().toByteArray(Charsets.UTF_8)
            require(bytes.size <= MAX_PAYLOAD)
            val signature = Crypto.sign(identity.privateKey, bytes)
            return GroupEvent(
                payloadB64 = Crypto.b64u(bytes),
                signatureB64 = Crypto.b64u(signature),
                bytes = bytes,
                body = body,
                id = Crypto.sha256Hex(bytes),
                op = op,
                bySpki = Crypto.b64u(identity.spkiDer),
                byId = identity.id,
                who = who,
                whoId = if (op == "remove") who else {
                    Crypto.idFromSpki(Crypto.unb64u(who)!!)
                },
                parents = parents,
                nonce = body.getString("nonce"),
            )
        }

        private fun build(groupId: String, map: Map<String, GroupEvent>): GroupLog {
            requireArg(map.size <= MAX_EVENTS, ErrorCode.BUSY, "too many events")
            val root = map[groupId]
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "root missing")
            requireArg(root.op == "root", ErrorCode.BAD_REQUEST, "root op")
            requireArg(root.parents.isEmpty(), ErrorCode.BAD_REQUEST, "root parents")
            requireArg(root.by == root.who, ErrorCode.BAD_REQUEST, "root identity")
            requireArg(root.byId == root.whoId, ErrorCode.BAD_REQUEST, "root id")
            requireArg(map.values.count { it.op == "root" } == 1, ErrorCode.BAD_REQUEST, "multiple roots")

            val ancestors = HashMap<String, Set<String>>()
            val visiting = HashSet<String>()
            fun closure(id: String): Set<String> {
                ancestors[id]?.let { return it }
                if (!visiting.add(id)) throw CoreException(ErrorCode.BAD_REQUEST, "cycle")
                val event = map[id] ?: throw CoreException(ErrorCode.BAD_REQUEST, "orphan")
                val result = LinkedHashSet<String>()
                for (parent in event.parents) {
                    requireArg(parent in map, ErrorCode.BAD_REQUEST, "orphan")
                    result.add(parent)
                    result.addAll(closure(parent))
                }
                visiting.remove(id)
                ancestors[id] = result
                return result
            }
            for (event in map.values) {
                requireArg(event.id == Crypto.sha256Hex(event.bytes), ErrorCode.BAD_REQUEST)
                requireArg(event.op != "root" || event.parents.isEmpty(), ErrorCode.BAD_REQUEST)
                if (event.op != "root") {
                    requireArg(event.parents.isNotEmpty(), ErrorCode.BAD_REQUEST, "empty parents")
                    requireArg(event.parents.size <= MAX_PARENTS, ErrorCode.BAD_REQUEST)
                    requireArg(
                        event.parents == event.parents.distinct().sorted(),
                        ErrorCode.BAD_REQUEST,
                        "parents not sorted",
                    )
                }
                requireArg(
                    event.parents.none { it !in map },
                    ErrorCode.BAD_REQUEST,
                    "orphan event",
                )
                closure(event.id)
            }

            val order = topologicalOrder(root, map)
            requireArg(order.size == map.size, ErrorCode.BAD_REQUEST, "disconnected events")

            val evaluator = MembershipEvaluator(map, ancestors, groupId)
            for (event in order) {
                if (event.op == "root") {
                    requireArg(event.by == event.who, ErrorCode.BAD_REQUEST, "bad root")
                    continue
                }
                val parentClosure = HashSet<String>()
                for (parent in event.parents) {
                    parentClosure.add(parent)
                    parentClosure.addAll(ancestors[parent] ?: emptySet())
                }
                val parentMembership = evaluator.evaluate(parentClosure)
                requireArg(
                    event.byId in parentMembership.members,
                    ErrorCode.FORBIDDEN,
                    "unauthorized signer",
                )
                when (event.op) {
                    "add" -> requireArg(
                        event.whoId !in parentMembership.revoked,
                        ErrorCode.FORBIDDEN,
                        "revoked identity",
                    )
                    "remove" -> {
                        requireArg(event.byId != event.whoId, ErrorCode.FORBIDDEN, "remove self")
                        requireArg(
                            event.whoId in parentMembership.members,
                            ErrorCode.FORBIDDEN,
                            "target not member",
                        )
                    }
                }
            }
            val finalMembership = evaluator.evaluate(map.keys)
            return GroupLog(groupId, map, finalMembership, ancestors)
        }

        private fun topologicalOrder(
            root: GroupEvent,
            map: Map<String, GroupEvent>,
        ): List<GroupEvent> {
            val result = ArrayList<GroupEvent>(map.size)
            val done = HashSet<String>()
            val pending = LinkedHashSet(map.keys)
            var progress = true
            while (pending.isNotEmpty() && progress) {
                progress = false
                val iterator = pending.iterator()
                while (iterator.hasNext()) {
                    val id = iterator.next()
                    val event = map[id]!!
                    if (event.parents.all { it in done }) {
                        result.add(event)
                        done.add(id)
                        iterator.remove()
                        progress = true
                    }
                }
            }
            if (done.size != map.size || root.id !in done) {
                throw CoreException(ErrorCode.BAD_REQUEST, "orphan or cyclic events")
            }
            return result
        }

        private fun strictString(obj: JSONObject, key: String): String {
            val value = obj.opt(key)
            requireArg(value is String, ErrorCode.BAD_REQUEST, "missing $key")
            return value as String
        }
    }
}

private class MembershipEvaluator(
    private val map: Map<String, GroupEvent>,
    private val ancestors: Map<String, Set<String>>,
    private val groupId: String,
) {
    private val rootId: String = map[groupId]!!.byId
    private val cache = HashMap<Set<String>, GroupMembership>()

    fun evaluate(closure: Set<String>): GroupMembership {
        cache[closure]?.let { return it }
        val result = compute(closure)
        cache[closure] = result
        return result
    }

    private fun compute(closure: Set<String>): GroupMembership {
        val removedEvents = closure.mapNotNull { map[it] }.filter { it.op == "remove" }
        val addEvents = closure.mapNotNull { map[it] }.filter { it.op == "add" }
        val allAddEventsByWho = addEvents.groupBy { it.whoId }

        var removed = removedEvents.map { it.whoId }.toSet()
        var tainted = emptySet<String>()
        var invalidAdds = emptySet<String>()
        val rounds = (addEvents.size + removedEvents.size + 2).coerceIn(2, MAX_ROUNDS)

        // Resolve the interaction between "a tainted identity cannot revoke"
        // and "an add by a revoked identity after its removal is invalid".
        // Taint propagates one add per round, so the bound covers the longest
        // dependency chain instead of a small fixed constant.
        for (round in 0 until rounds) {
            val effectiveRemoves = removedEvents.filter { it.byId !in tainted }
            val newRemoved = effectiveRemoves.map { it.whoId }.toSet()
            val (newTainted, newInvalid) = taint(
                addEvents = addEvents,
                addsByWho = allAddEventsByWho,
                removed = newRemoved,
                removeEvents = effectiveRemoves,
                seedTainted = tainted,
            )
            if (newRemoved == removed && newTainted == tainted && newInvalid == invalidAdds) {
                removed = newRemoved
                tainted = newTainted
                invalidAdds = newInvalid
                break
            }
            removed = newRemoved
            tainted = newTainted
            invalidAdds = newInvalid
        }

        val members = LinkedHashSet<String>()
        if (rootId !in removed) members.add(rootId)
        for (add in addEvents) {
            if (add.id !in invalidAdds && add.whoId !in removed) members.add(add.whoId)
        }
        return GroupMembership(members, removed)
    }

    private fun taint(
        addEvents: List<GroupEvent>,
        addsByWho: Map<String, List<GroupEvent>>,
        removed: Set<String>,
        removeEvents: List<GroupEvent>,
        seedTainted: Set<String>,
    ): Pair<Set<String>, Set<String>> {
        var tainted = seedTainted
        var invalid = emptySet<String>()
        val rounds = (addEvents.size + 2).coerceIn(2, MAX_ROUNDS)
        for (round in 0 until rounds) {
            val newInvalid = addEvents.filter { add ->
                if (add.byId in tainted) return@filter true
                if (add.byId !in removed) return@filter false
                val legitimized = removeEvents.any { removal ->
                    removal.whoId == add.byId && add.id in (ancestors[removal.id] ?: emptySet())
                }
                !legitimized
            }.map { it.id }.toSet()
            val newTainted = LinkedHashSet<String>()
            for ((who, events) in addsByWho) {
                if (who == rootId) continue
                if (events.all { it.id in newInvalid }) newTainted.add(who)
            }
            if (newInvalid == invalid && newTainted == tainted) {
                return Pair(newTainted, newInvalid)
            }
            invalid = newInvalid
            tainted = newTainted
        }
        return Pair(tainted, invalid)
    }

    companion object {
        private const val MAX_ROUNDS = 8192
    }
}
