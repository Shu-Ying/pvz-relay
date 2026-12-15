#include "../../client/src/Lawn/System/RelayCoop.h"
#include "../../client/src/Lawn/System/RelayCoopFrameMath.h"
#include "../../client/src/Lawn/System/PlantStarSave.h"
#include "../../client/src/Lawn/Widget/CoopHudLayout.h"
#include "../../client/src/SexyAppFramework/Common.h"

#include <cassert>

using namespace RelayCoop;

// The standalone test does not initialize the game logger.
void Sexy::DispatchLogLn(SexyLogPriority, std::string_view) {}
// This standalone fixture has no held augments or game resource registry.
std::span<const RelayPerkDefinition> GetRelayPerkDefinitions() { return {}; }

constexpr auto ChooseRoll(int choice)
{
	return [choice](int count) { return choice < count ? choice : -1; };
}

static_assert(ResolvePerkVote(2, 2, true, false, 3, ChooseRoll(0)) == 2);
static_assert(ResolvePerkVote(2, 1, true, false, 3, ChooseRoll(0)) == -1);
static_assert(ResolvePerkVote(2, 1, true, true, 3, ChooseRoll(0)) == 2);
static_assert(ResolvePerkVote(2, 1, true, true, 3, ChooseRoll(1)) == 1);
static_assert(ResolvePerkVote(-1, 1, true, true, 3, ChooseRoll(0)) == 1);
static_assert(ResolvePerkVote(-1, -1, true, true, 3, ChooseRoll(2)) == 2);
static_assert(ResolvePerkVote(2, -1, false, false, 3, ChooseRoll(0)) == 2);
static_assert(ResolvePerkVote(-1, -1, true, true, 0, ChooseRoll(0)) == -1);

constexpr bool CoopHudFits()
{
	using namespace CoopHudLayout;
	for (const int margin : {0, 8, 28, 100, 150})
	{
		for (int count = 6; count <= 11; ++count)
		{
			const auto layout = ForViewport(count, -margin, 800 + margin);
			const int menuRight = layout.RightAnchor(MenuX + MenuWidth);
			if (layout.p1Count + layout.p2Count != count ||
				layout.BankWidth(0) + layout.BankX(0) > layout.ToolX(0) ||
				layout.ToolX(0) + ToolWidth + layout.coopGap != layout.BankX(1) ||
				layout.BankWidth(1) + layout.BankX(1) > layout.ToolX(1) ||
				layout.End() + 12 > menuRight - MenuWidth || menuRight > layout.screenRight ||
				layout.coopGap < 16 || layout.coopGap > 32 ||
				layout.cardPitch < 40 || layout.cardPitch > CardWidth ||
				layout.BankX(0) != 12 - margin ||
				layout.SoloShift() != -std::clamp(margin - 12, 0, 100))
				return false;
			for (int owner = 0; owner < 2; ++owner)
			{
				const int cards = owner ? layout.p2Count : layout.p1Count;
				for (int order = 0; order < cards; ++order)
					if (layout.CardX(owner, order) < layout.BankX(owner) + SunWidth ||
						layout.CardX(owner, order) + layout.cardPitch > layout.BankX(owner) + layout.BankWidth(owner) - EndCapWidth ||
						(order + 1 < cards && layout.CardX(owner, order) + layout.cardPitch > layout.CardX(owner, order + 1)))
						return false;
			}
		}
	}
	return ForViewport(11, -100, 900).cardPitch == CardWidth && ForViewport(11, -100, 900).coopGap == 32;
}
static_assert(CoopHudFits());

int main(int argc, char** argv)
{
	if (argc != 2)
		return 2;
	{
		using namespace RelayCoopFrame;
		static_assert(LanBudgetMs(1157) == 4 && LanBudgetMs(1158) == 7);
		static_assert(LanBudgetMs(10029) == 30 && LanBudgetMs(32936) == 92);
		FrameMatchCache cache;
		const std::vector<int> before{7, 2, 7, 0}, after{7, 7, 2, 7, 0};
		int calls = 0;
		auto key = [&](int id) { ++calls; return id; };
		cache.Match(1, 10, 11, before, after, key);
		assert((cache.prevIndexForCurr == std::vector<int>{0, 2, 1, -1, -1}));
		cache.Match(1, 10, 11, before, after, key);
		assert(calls == 9);
		cache.Match(2, 10, 11, before, after, key);
		assert(calls == 18);
		cache.Clear();
		assert(cache.prevIndexForCurr.empty());

		PlaybackClock clock;
		double time = 1000, arrival = 1000;
		for (int i = 0; i < 40; ++i)
		{
			const double dt = i % 3 == 0 ? 40 : 30;
			arrival += dt;
			const auto next = clock.Advance(time, arrival, dt, static_cast<uint32_t>(dt / 10), 1);
			assert(next > time && std::abs(next - arrival) < 1);
			time = next;
		}
		assert(clock.Delay() > 33 && clock.Delay() < 50);
		assert(clock.EarlierPair(time, time - 30));
		assert(!clock.EarlierPair(time + 25, time - 30));
		assert(PlaybackClock::Alpha(100, 134, 117) == 0.5);
		assert(PlaybackClock::Alpha(100, 134, 200) == 1.25);
		assert(PlaybackClock::Alpha(0, 125, 300) == 1.2);
		assert(PlaybackClock::Alpha(100, 134, 90) == 0);
		clock.jitter = 100;
		assert(clock.Delay() == 120);
	}
	const Header header{Kind::DualHudState, Phase::Draft, 8, 8, 10, 19, 0};
	DualHudState hud;
	hud.stateVersion = 5;
	hud.p1Sun = 125;
	hud.p2Sun = 75;
	hud.butterCooldownTicks = 4500;
	hud.voteRemainingMs = 1234;
	hud.voteRevision = 8;
	hud.p1Vote = 1;
	hud.p2Vote = 2;
	hud.voteOptions = {"damage", "plant-health", "seed-cooldown"};
	hud.loadoutRevision = 19;
	hud.seedPool = {0, 1, 48};
	hud.readyMask = 2;
	hud.slots = {{0, Role::P1, 0, 1, 255, 1, 1, 50, 100, 200, 4, 6, 11},
		{1, Role::P2, 0, 48, 2, 1, 2, 100, 0, 200, 0, 1, 22}};

	const auto payload = EncodeHud(hud);
	const auto packet = Encode(header, payload);
	const auto decodedHeader = DecodeHeader(packet);
	assert(decodedHeader && decodedHeader->kind == header.kind && decodedHeader->boardEpoch == header.boardEpoch);
	const auto decodedHud = DecodeHud(std::string_view(packet).substr(HeaderBytes));
	assert(decodedHud && EncodeHud(*decodedHud) == payload);
	for (size_t size = 0; size < payload.size(); ++size)
		assert(!DecodeHud(std::string_view(payload).substr(0, size)));
	auto invalid = hud;
	invalid.slots[1].owner = Role::P1;
	assert(!DecodeHud(EncodeHud(invalid)));
	invalid = hud;
	invalid.p2Vote = 3;
	assert(!DecodeHud(EncodeHud(invalid)));
	hud.voteOptions.clear();
	hud.plantOptions = {0, 1, 2};
	hud.plantRound = 1;
	hud.plantRounds = 3;
	hud.progress = DualHudState::Progress{7, 20, 10, 62, 40, 2, 0, 2, 4};
	const auto extended = EncodeHud(hud);
	const auto decodedExtended = DecodeHud(extended);
	assert(decodedExtended && EncodeHud(*decodedExtended) == extended);
	invalid = hud;
	invalid.progress->wave = 21;
	assert(!DecodeHud(EncodeHud(invalid)));
	invalid = hud;
	invalid.plantOptions[0] = 255;
	assert(!DecodeHud(EncodeHud(invalid)));

	const CursorState cursor{8, 5, 9, 0, 321};
	assert(DecodeCursor(EncodeCursor(cursor)) == cursor);
	auto pixel = cursor;
	pixel.x = 799;
	pixel.y = 599;
	assert(EncodeCursor(pixel).size() == 8);
	assert(DecodeCursor(EncodeCursor(pixel, true)) == pixel);
	pixel.x = 800;
	assert(!DecodeCursor(EncodeCursor(pixel, true)));
	assert(!DecodeCursor(EncodeCursor({9, 5, 9, 0, 321})));
	assert(!DecodeCursor(EncodeCursor({8, 5, 9, 2, 321})));

	const auto dir = std::filesystem::path(argv[1]);
	if (!std::filesystem::create_directory(dir))
		return 3;
	const auto first = dir / "p1.json";
	const auto second = dir / "p2.json";
	PlantStarSave primary;
	primary.Load(first);
	primary.RecordStat("peashooter", "damageDealt", 5);
	primary.Save();

	PlantStarSave partner;
	partner.Load(second);
	const PlantStarSave::Counters delta{{"peashooter", {{"damageDealt", 17}}}};
	assert(partner.ApplyCoopBatch("lan-room-1", 1, delta));
	assert(partner.ApplyCoopBatch("lan-room-1", 1, delta));
	assert(partner.GetStat("peashooter", "damageDealt") == 17);

	PlantStarSave reloaded;
	reloaded.Load(second);
	assert(reloaded.ApplyCoopBatch("lan-room-1", 1, delta));
	assert(reloaded.GetStat("peashooter", "damageDealt") == 17);
	assert(reloaded.ApplyCoopBatch("lan-room-1", 2, delta));
	assert(reloaded.GetStat("peashooter", "damageDealt") == 34);
	assert(primary.GetStat("peashooter", "damageDealt") == 5);

	// Phase 3: 4-tier priority budget (particles dropped before zombies/plants/hotspots).
	{
		using namespace RelayCoopFrame;
		std::vector<BudgetCandidate> candidates{
			{0, Priority::Low, 100},
			{1, Priority::High, 80},
			{2, Priority::Medium, 60},
			{3, Priority::Low, 100},
			{4, Priority::Critical, 50}
		};
		const auto packed = PackPriorityBudget(candidates, 200);
		assert(packed.truncatedCritical == 0);
		assert(packed.truncatedDecorative == 2);
		assert(packed.acceptedIndices.size() == 3);
		assert(packed.acceptedIndices[0] == 4);
		assert(packed.acceptedIndices[1] == 1);
		assert(packed.acceptedIndices[2] == 2);
	}

	// Phase 3: cyclic animTime interpolation & discontinuity snap.
	{
		using namespace RelayCoopFrame;
		const float wrapped = InterpolateAnimTime(0.95f, 0.05f, true, 0.5f);
		assert(std::abs(wrapped - 0.0f) < 0.001f || std::abs(wrapped - 1.0f) < 0.001f);
		assert(ShouldSnapEntity(100.0f, 100.0f, 105.0f, 100.0f, true, 1, 1));
		assert(ShouldSnapEntity(100.0f, 100.0f, 200.0f, 100.0f, false, 1, 1));
		assert(ShouldSnapEntity(100.0f, 100.0f, 105.0f, 100.0f, false, 1, 2));
		assert(!ShouldSnapEntity(100.0f, 100.0f, 120.0f, 100.0f, false, 1, 1));
	}

	// Phase 3: hotspot short-window history & boardEpoch audio tracker.
	{
		using namespace RelayCoopFrame;
		HotspotHistory history;
		history.Record(10, 1000, {HotspotEntry{3, 42, 320, 240, 30}});
		assert(history.Find(10, 3, 42, 1200) != nullptr);
		assert(history.Find(10, 3, 42, 1800) == nullptr);
		assert(history.FindByCoords(10, 3, 332, 245, 1200) != nullptr);

		AudioEpochTracker audio;
		assert(audio.ResetIfEpochChanged(100));
		assert(audio.Accept(100, 1));
		assert(!audio.Accept(100, 1));
		assert(!audio.Accept(99, 2));
		assert(audio.ResetIfEpochChanged(101));
		assert(audio.Accept(101, 1));

		SwipeCollectLimiter limiter;
		assert(limiter.TryAcquire(101, 1000));
		assert(!limiter.TryAcquire(101, 1020)); // throttled & deduped
		assert(!limiter.TryAcquire(102, 1020)); // throttled (<50ms)
		assert(limiter.TryAcquire(102, 1060));  // distinct coin after 50ms
		assert(!limiter.TryAcquire(101, 1300)); // still within 400ms TTL
		assert(limiter.TryAcquire(101, 1450));  // re-allowed after 400ms TTL
		limiter.Reset();
		assert(limiter.ActiveCount() == 0);
		assert(limiter.TryAcquire(101, 1460));
	}
}
