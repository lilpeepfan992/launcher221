package com.horizon.core.mixin;

import com.google.gson.Gson;
import com.google.gson.JsonObject;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.server.PlayerManager;
import net.minecraft.server.integrated.IntegratedServer;
import net.minecraft.text.ClickEvent;
import net.minecraft.text.Text;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * LAN-инвайт: когда игрок жмёт «Открыть для сети», лаунчер (launcher21) замечает
 * новый порт и пишет <game>/horizonlink/invite.json. Здесь мы ждём файл, читаем
 * "best" (адрес для друзей) и присылаем его прямо в чат Minecraft — клик копирует
 * адрес в буфер обмена. Гостям ничего не нужно: обычное Direct Connect.
 *
 * ВАЖНО (этап сборки): имена методов/классов рассчитаны на unobfuscated 26.x
 * (official names). Если в 26.3 сигнатура initServer отличается — правится здесь,
 * игровой код не затрагивается. Весь вызов в try/catch: мод никогда не роняет игру.
 */
@Mixin(IntegratedServer.class)
public abstract class IntegratedServerMixin {

    @Inject(method = "initServer", at = @At("TAIL"))
    private void horizoncore$lanInvite(CallbackInfo ci) {
        final IntegratedServer self = (IntegratedServer) (Object) this;
        Thread t = new Thread(() -> {
            try {
                Path invite = FabricLoader.getInstance().getGameDir()
                        .resolve("horizonlink").resolve("invite.json");
                JsonObject best = null;
                // лаунчер замечает порт ≤2 сек; ждём до 15 сек
                for (int i = 0; i < 75 && best == null; i++) {
                    if (Files.isRegularFile(invite)) {
                        try {
                            JsonObject j = new Gson().fromJson(Files.readString(invite), JsonObject.class);
                            if (j != null && j.has("best")) best = j;
                        } catch (Exception ignored) { }
                    }
                    if (best == null) Thread.sleep(200);
                }
                if (best == null || !self.isRunning()) return;
                String addr = best.has("best") && !best.get("best").isJsonNull()
                        ? best.get("best").getAsString() : null;
                String lan = best.has("lan") && !best.get("lan").isJsonNull()
                        ? best.get("lan").getAsString() : null;
                if (addr == null) return;
                PlayerManager pm = self.getPlayerManager();
                if (pm == null) return;
                // основная строка: адрес для друзей (клик — копирование)
                pm.broadcast(Text.literal("[Horizon] ")
                        .append(Text.literal("LAN world is open! Invite: "))
                        .append(Text.literal(addr).styled(s -> s
                                .withClickEvent(new ClickEvent(ClickEvent.Action.COPY_TO_CLIPBOARD, addr))
                                .withUnderline(true))), false);
                if (lan != null && !lan.equals(addr)) {
                    pm.broadcast(Text.literal("[Horizon] ")
                            .append(Text.literal("Friends on the same Wi-Fi: "))
                            .append(Text.literal(lan).styled(s -> s
                                    .withClickEvent(new ClickEvent(ClickEvent.Action.COPY_TO_CLIPBOARD, lan))
                                    .withUnderline(true))), false);
                }
                pm.broadcast(Text.literal("[Horizon] Send the invite to friends — they just use Direct Connect."), false);
            } catch (Throwable e) {
                // LAN-инвайт — необязательная функция, никогда не роняем игру
                try {
                    com.horizon.core.HorizonCore.LOG.warn("[HorizonCore] LAN invite failed: {}", e.toString());
                } catch (Throwable ignored) { }
            }
        }, "HorizonCore-LanInvite");
        t.setDaemon(true);
        t.start();
    }
}
