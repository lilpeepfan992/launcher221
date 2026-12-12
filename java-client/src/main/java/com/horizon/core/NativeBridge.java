package com.horizon.core;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.file.Path;

/**
 * Мост к Rust-ядрам (крейт kernels/, cdylib horizon_kernels).
 * FFM API стабилен с JDK 22; launcher21 кладёт библиотеку в natives/.
 * Текущий ABI: horizon_kernels_version() -> int, horizon_noise_eval(f32, f32, f32) -> f32.
 * Этап 5 добавит horizon_mesher_build (см. kernels/src/lib.rs).
 */
public final class NativeBridge {
    private static final Linker LINKER = Linker.nativeLinker();
    private static MethodHandle versionHandle;
    private static MethodHandle noiseHandle;

    private NativeBridge() {
    }

    /** Вызывается на старте после того, как launcher21 распаковал нативы. */
    public static void load(Path libPath) {
        SymbolLookup lib = SymbolLookup.libraryLookup(libPath, Arena.global());
        // Даунколл-хендлы создаются один раз: их создание аллоцирует,
        // поэтому в горячем пути (каждый кадр/чанк) недопустимо.
        versionHandle = LINKER.downcallHandle(
                lib.find("horizon_kernels_version").orElseThrow(
                        () -> new IllegalStateException("horizon_kernels_version not found in " + libPath)),
                FunctionDescriptor.of(ValueLayout.JAVA_INT));
        noiseHandle = LINKER.downcallHandle(
                lib.find("horizon_noise_eval").orElseThrow(
                        () -> new IllegalStateException("horizon_noise_eval not found in " + libPath)),
                FunctionDescriptor.of(ValueLayout.JAVA_FLOAT,
                        ValueLayout.JAVA_FLOAT, ValueLayout.JAVA_FLOAT, ValueLayout.JAVA_FLOAT));
        HorizonCore.LOG.info("[NativeBridge] Rust-ядра загружены: {}", libPath);
    }

    private static IllegalStateException notLoaded() {
        return new IllegalStateException("NativeBridge.load() не вызван — нативы не распакованы launcher21?");
    }

    public static int kernelsVersion() {
        MethodHandle h = versionHandle;
        if (h == null) {
            throw notLoaded();
        }
        try {
            return (int) h.invoke();
        } catch (Throwable t) {
            throw new IllegalStateException("kernelsVersion call failed", t);
        }
    }

    public static float noiseEval(float x, float y, float z) {
        MethodHandle h = noiseHandle;
        if (h == null) {
            throw notLoaded();
        }
        try {
            return (float) h.invokeExact(x, y, z);
        } catch (Throwable t) {
            throw new IllegalStateException("noiseEval call failed", t);
        }
    }
}
