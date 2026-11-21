package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class GroupLogTest {
    private fun spki(identity: DeviceIdentity): String = Crypto.b64u(identity.spkiDer)

    private fun envelopes(log: GroupLog): List<JSONObject> {
        val array = log.envelopes()
        return (0 until array.length()).map { array.getJSONObject(it) }
    }

    private fun signed(
        identity: DeviceIdentity,
        op: String,
        who: String,
        parents: List<String>,
    ): JSONObject {
        val body = JSONObject()
            .put("op", op)
            .put("by", spki(identity))
            .put("who", who)
            .put("parents", JSONArray(parents.sorted()))
            .put("nonce", Crypto.nonce())
        val bytes = body.toString().toByteArray(Charsets.UTF_8)
        return JSONObject()
            .put("p", Crypto.b64u(bytes))
            .put("s", Crypto.b64u(Crypto.sign(identity.privateKey, bytes)))
    }

    private fun expectCode(code: String, block: () -> Unit) {
        try {
            block()
            fail("expected $code")
        } catch (e: CoreException) {
            assertEquals(e.code, code)
        }
    }

    @Test
    fun rootDefinesTheOnlyInitialMember() {
        val a = SoftwareIdentity.create()
        val log = GroupLog.create(a)
        assertEquals(setOf(a.id), log.members())
        assertTrue(log.revoked().isEmpty())
        assertEquals(1, log.eventCount())
        assertEquals(log.root.id, log.groupId)
        assertEquals(a.id, log.root.byId)
        assertTrue(log.root.parents.isEmpty())
        assertEquals(listOf(log.root.id), log.heads())
        assertEquals(log.groupId, Crypto.sha256Hex(log.root.bytes))
    }

    @Test
    fun membersCanAddAndRemovalPropagatesWithoutTouchingTheirAdds() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val log = GroupLog.create(a)
            .append(a, "add", spki(b))
            .append(b, "add", spki(c))
        assertEquals(setOf(a.id, b.id, c.id), log.members())

        val removed = log.append(a, "remove", b.id)
        assertEquals(setOf(a.id, c.id), removed.members())
        assertEquals(setOf(b.id), removed.revoked())
        assertFalse(removed.members().contains(b.id))

        expectCode(ErrorCode.NOT_FOUND) { removed.append(a, "remove", b.id) }
        expectCode(ErrorCode.FORBIDDEN) { removed.append(a, "remove", a.id) }
        expectCode(ErrorCode.FORBIDDEN) { removed.append(b, "remove", c.id) }
        expectCode(ErrorCode.FORBIDDEN) { removed.append(a, "add", spki(b)) }
    }

    @Test
    fun eventsUseCurrentDagHeadsAsSortedParents() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val base = GroupLog.create(a).append(a, "add", spki(b))
        val oldIds = base.eventsById.keys
        val afterC = base.append(b, "add", spki(c))
        val newEvent = afterC.eventsById.keys.filter { it !in oldIds }.single()
        assertEquals(base.heads(), afterC.eventsById.getValue(newEvent).parents)
        assertEquals(listOf(newEvent), afterC.heads())

        val branchRemove = base.append(a, "remove", b.id)
        val branchAdd = base.append(a, "add", spki(c))
        val merged = branchRemove.merge(envelopes(branchAdd))
        assertEquals(2, merged.heads().size)
        val before = merged.eventsById.keys
        val appended = merged.append(a, "add", spki(SoftwareIdentity.create()))
        val added = appended.eventsById.keys.filter { it !in before }.single()
        assertEquals(merged.heads(), appended.eventsById.getValue(added).parents)
    }

    @Test
    fun mergeRejectsOtherRootsOrphansAndUnsignedSigners() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val log = GroupLog.create(a)
        val other = GroupLog.create(b)
        expectCode(ErrorCode.BAD_REQUEST) { log.merge(envelopes(other)) }
        expectCode(ErrorCode.BAD_REQUEST) {
            log.merge(listOf(signed(a, "add", spki(c), listOf("f".repeat(64)))))
        }
        expectCode(ErrorCode.BAD_REQUEST) {
            log.merge(listOf(signed(a, "add", spki(c), emptyList())))
        }
        expectCode(ErrorCode.FORBIDDEN) {
            log.merge(listOf(signed(b, "add", spki(c), listOf(log.root.id))))
        }
        expectCode(ErrorCode.BAD_REQUEST) {
            log.merge(listOf(signed(a, "add", spki(c), listOf(log.root.id, log.root.id))))
        }
        expectCode(ErrorCode.BAD_REQUEST) {
            log.merge(listOf(signed(a, "root", spki(a), emptyList())))
        }
    }

    @Test
    fun tamperedEnvelopesAreRejectedBeforeMembershipChanges() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val log = GroupLog.create(a).append(a, "add", spki(b))
        val envelope = envelopes(log).first { it.getString("p") != log.root.payloadB64 }
        val signature = envelope.getString("s")
        val tamperedSignature = JSONObject()
            .put("p", envelope.getString("p"))
            .put("s", (if (signature[0] == 'A') 'B' else 'A') + signature.drop(1))
        expectCode(ErrorCode.FORBIDDEN) { log.merge(listOf(tamperedSignature)) }

        val payload = envelope.getString("p")
        val tamperedPayload = JSONObject()
            .put("p", payload.dropLast(1))
            .put("s", signature)
        expectCode(ErrorCode.BAD_REQUEST) { log.merge(listOf(tamperedPayload)) }

        expectCode(ErrorCode.BAD_REQUEST) {
            GroupLog.decodeEnvelope(JSONObject().put("p", payload))
        }
        expectCode(ErrorCode.BAD_REQUEST) {
            GroupLog.decodeEnvelope(JSONObject().put("p", "!!!").put("s", signature))
        }
    }

    @Test
    fun additionsSeenBeforeRemovalStayValid() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val e = SoftwareIdentity.create()
        val log = GroupLog.create(a)
            .append(a, "add", spki(b))
            .append(b, "add", spki(e))
            .append(a, "remove", b.id)
        assertEquals(setOf(a.id, e.id), log.members())
        assertEquals(setOf(b.id), log.revoked())
    }

    @Test
    fun concurrentAdditionsByARemovedIdentityAndTheirDescendantsAreInvalid() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val d = SoftwareIdentity.create()
        val f = SoftwareIdentity.create()
        val base = GroupLog.create(a).append(a, "add", spki(b))

        val revocation = base.append(a, "remove", b.id)
        val addD = base.append(b, "add", spki(d))
        val addF = addD.append(d, "add", spki(f))
        val merged = revocation.merge(envelopes(addF))

        assertEquals(setOf(a.id), merged.members())
        assertEquals(setOf(b.id), merged.revoked())
        assertFalse(merged.members().contains(d.id))
        assertFalse(merged.members().contains(f.id))
    }

    @Test
    fun concurrentRemovalAndAdditionOfAnotherDeviceConverge() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val base = GroupLog.create(a).append(a, "add", spki(b))
        val removal = base.append(a, "remove", b.id)
        val addition = base.append(a, "add", spki(c))
        val one = removal.merge(envelopes(addition))
        val two = addition.merge(envelopes(removal))
        assertEquals(setOf(a.id, c.id), one.members())
        assertEquals(one.members(), two.members())
        assertEquals(one.revoked(), two.revoked())
        assertEquals(one.eventsById.keys, two.eventsById.keys)
    }

    @Test
    fun simultaneousMutualRemovalsBothTakeEffectAndKeepEarlierAdds() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val base = GroupLog.create(a)
            .append(a, "add", spki(b))
            .append(b, "add", spki(c))

        val removeB = base.append(a, "remove", b.id)
        val removeA = base.append(b, "remove", a.id)
        val merged = removeB.merge(envelopes(removeA))

        assertEquals(setOf(c.id), merged.members())
        assertEquals(setOf(a.id, b.id), merged.revoked())
        assertEquals(merged.members(), removeA.merge(envelopes(removeB)).members())
    }

    @Test
    fun aRevokedIdentityCannotBeReAddedButANewIdentityCan() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val b2 = SoftwareIdentity.create()
        val log = GroupLog.create(a)
            .append(a, "add", spki(b))
            .append(a, "remove", b.id)
        expectCode(ErrorCode.FORBIDDEN) { log.append(a, "add", spki(b)) }
        val withNew = log.append(a, "add", spki(b2))
        assertEquals(setOf(a.id, b2.id), withNew.members())
        assertFalse(withNew.members().contains(b.id))
    }

    @Test
    fun mergingIsIdempotentAndNoncesKeepSeparateAddsDistinct() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val log = GroupLog.create(a).append(a, "add", spki(b))
        assertEquals(log.members(), log.merge(envelopes(log)).members())
        assertEquals(log.eventCount(), log.merge(envelopes(log)).eventCount())

        val first = log.append(a, "add", spki(SoftwareIdentity.create()))
        val second = first.append(a, "add", spki(SoftwareIdentity.create()))
        assertNotEquals(first.heads().single(), second.heads().single())
        val addIds = second.eventsById.values.filter { it.op == "add" }.map { it.id }
        assertEquals(addIds.size, addIds.distinct().size)
    }

    @Test
    fun loadingRequiresACompleteRootAndRequestedMembers() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val log = GroupLog.create(a).append(a, "add", spki(b))
        val loaded = GroupLog.fromEnvelopes(envelopes(log), setOf(a.id, b.id))
        assertEquals(setOf(a.id, b.id), loaded.members())
        expectCode(ErrorCode.FORBIDDEN) {
            GroupLog.fromEnvelopes(envelopes(log), setOf(a.id, SoftwareIdentity.create().id))
        }
        expectCode(ErrorCode.BAD_REQUEST) { GroupLog.fromEnvelopes(emptyList()) }
        val duplicateAdd = envelopes(log).first { it.getString("p") != log.root.payloadB64 }
        assertEquals(
            loaded.eventCount(),
            GroupLog.fromEnvelopes(envelopes(log) + duplicateAdd).eventCount(),
        )
    }

    @Test
    fun appendingRequiresTheSignerToBeACurrentMember() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val log = GroupLog.create(a)
        expectCode(ErrorCode.FORBIDDEN) { log.append(b, "add", spki(c)) }
        val joined = log.append(a, "add", spki(b))
        expectCode(ErrorCode.BAD_REQUEST) { joined.append(b, "add", "not-a-spki") }
        expectCode(ErrorCode.BAD_REQUEST) { joined.append(b, "remove", "not-a-device") }
        expectCode(ErrorCode.BAD_REQUEST) { joined.append(b, "rename", spki(c)) }
    }
}
