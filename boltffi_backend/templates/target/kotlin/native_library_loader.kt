    init {
        val androidLibrary = {{ native_libraries.android() }}
        val desktopPreferredLibrary = {{ native_libraries.desktop_jni() }}
        val desktopFallbackLibrary = {{ native_libraries.desktop_fallback() }}
        val vmName = System.getProperty("java.vm.name").orEmpty()
        val isAndroidRuntime =
            vmName.contains("dalvik", ignoreCase = true) ||
            vmName.contains("art", ignoreCase = true)
        if (isAndroidRuntime) {
            System.loadLibrary(androidLibrary)
{%- if native_libraries.bundled_desktop_loader() %}
        } else {
            loadDesktopLibraries(desktopPreferredLibrary, desktopFallbackLibrary)
        }
{%- elif native_libraries.system_desktop_loader() %}
        } else {
            System.loadLibrary(desktopFallbackLibrary)
        }
{%- else %}
        }
{%- endif %}
    }
{%- if native_libraries.bundled_desktop_loader() %}

    @Volatile
    private var bundledLibraryDirectory: java.io.File? = null

    private fun loadDesktopLibraries(preferredLibrary: String, fallbackLibrary: String) {
        var preferredFailure = tryLoadDesktopLibrary(preferredLibrary)
        if (preferredFailure == null) {
            return
        }

        if (tryLoadDesktopLibrary(fallbackLibrary) == null) {
            preferredFailure = tryLoadDesktopLibrary(preferredLibrary)
            if (preferredFailure == null) {
                return
            }
        }

        val resources = bundledLibraryResourceCandidates(System.mapLibraryName(preferredLibrary))
        throw UnsatisfiedLinkError(
            "Could not load native library '$preferredLibrary'\n" +
                "Searched JVM resources ${resources.joinToString()} and java.library.path\n" +
                "For Kotlin Multiplatform, run boltffi pack kmp --experimental and include src/jvmMain/resources\n" +
                "For Android Kotlin bindings used on desktop, enable targets.android.kotlin.desktop_pack.enabled, " +
                "run boltffi pack android and include desktopJniLibs in the JVM resource path " +
                "or set targets.android.kotlin.desktop_pack.output to a JVM resource directory"
        ).apply { initCause(preferredFailure) }
    }

    private fun tryLoadDesktopLibrary(libraryName: String): UnsatisfiedLinkError? {
        val bundledFailure = try {
            if (loadBundledLibraryIfPresent(libraryName)) {
                return null
            }
            null
        } catch (error: UnsatisfiedLinkError) {
            error
        }
        return try {
            System.loadLibrary(libraryName)
            null
        } catch (error: UnsatisfiedLinkError) {
            bundledFailure?.apply { addSuppressed(error) } ?: error
        }
    }

    private fun loadBundledLibraryIfPresent(libraryName: String): Boolean {
        val mappedName = System.mapLibraryName(libraryName)
        for (resourcePath in bundledLibraryResourceCandidates(mappedName)) {
            Native::class.java.getResourceAsStream(resourcePath)?.use { input ->
                val extracted = extractBundledLibrary(resourcePath, input)
                System.load(extracted.absolutePath)
                return true
            }
        }
        return false
    }

    private fun extractBundledLibrary(
        resourcePath: String,
        input: java.io.InputStream,
    ): java.io.File {
        val fileName = resourcePath.substringAfterLast('/')
        val directoryPath = bundledLibraryDirectory().toPath()
        val destination = directoryPath.resolve(fileName).normalize()
        if (
            fileName.isEmpty() ||
                destination.parent != directoryPath ||
                destination.fileName?.toString() != fileName
        ) {
            throw java.io.IOException("invalid native library extraction path")
        }
        synchronized(this) {
            if (java.nio.file.Files.exists(destination, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                val existing = java.nio.file.Files.readAttributes(
                    destination,
                    java.nio.file.attribute.BasicFileAttributes::class.java,
                    java.nio.file.LinkOption.NOFOLLOW_LINKS,
                )
                if (existing.isSymbolicLink || !existing.isRegularFile) {
                    throw java.io.IOException("extracted native library is not a regular file")
                }
                return destination.toFile()
            }
            try {
                java.nio.file.Files.newOutputStream(
                    destination,
                    java.nio.file.StandardOpenOption.CREATE_NEW,
                    java.nio.file.StandardOpenOption.WRITE,
                ).use { output ->
                    input.copyTo(output)
                }
                val attributes = java.nio.file.Files.readAttributes(
                    destination,
                    java.nio.file.attribute.BasicFileAttributes::class.java,
                    java.nio.file.LinkOption.NOFOLLOW_LINKS,
                )
                if (attributes.isSymbolicLink || !attributes.isRegularFile) {
                    throw java.io.IOException("extracted native library is not a regular file")
                }
                val extracted = destination.toFile()
                extracted.deleteOnExit()
                return extracted
            } catch (failure: Throwable) {
                try {
                    java.nio.file.Files.deleteIfExists(destination)
                } catch (cleanupFailure: Throwable) {
                    if (cleanupFailure !== failure) {
                        failure.addSuppressed(cleanupFailure)
                    }
                }
                throw failure
            }
        }
    }

    private fun bundledLibraryDirectory(): java.io.File {
        bundledLibraryDirectory?.let { return it }
        synchronized(this) {
            bundledLibraryDirectory?.let { return it }
            val temporaryRoot = System.getProperty("java.io.tmpdir").orEmpty()
            if (temporaryRoot.isEmpty()) {
                throw java.io.IOException("temporary directory property is unavailable")
            }
            val temporaryDirectory = java.nio.file.Paths.get(temporaryRoot).toRealPath()
            val temporaryAttributes = java.nio.file.Files.readAttributes(
                temporaryDirectory,
                java.nio.file.attribute.BasicFileAttributes::class.java,
                java.nio.file.LinkOption.NOFOLLOW_LINKS,
            )
            if (temporaryAttributes.isSymbolicLink || !temporaryAttributes.isDirectory) {
                throw java.io.IOException("temporary directory is unavailable")
            }
            val supportsPosix = java.nio.file.Files.getFileStore(temporaryDirectory)
                .supportsFileAttributeView(java.nio.file.attribute.PosixFileAttributeView::class.java)
            val ownerPermissions = java.util.EnumSet.of(
                java.nio.file.attribute.PosixFilePermission.OWNER_READ,
                java.nio.file.attribute.PosixFilePermission.OWNER_WRITE,
                java.nio.file.attribute.PosixFilePermission.OWNER_EXECUTE,
            )
            var createdPath: java.nio.file.Path? = null
            try {
                val created = if (supportsPosix) {
                    java.nio.file.Files.createTempDirectory(
                        temporaryDirectory,
                        "boltffi-native-",
                        java.nio.file.attribute.PosixFilePermissions.asFileAttribute(ownerPermissions),
                    )
                } else {
                    java.nio.file.Files.createTempDirectory(temporaryDirectory, "boltffi-native-")
                }
                createdPath = created
                val createdAttributes = java.nio.file.Files.readAttributes(
                    created,
                    java.nio.file.attribute.BasicFileAttributes::class.java,
                    java.nio.file.LinkOption.NOFOLLOW_LINKS,
                )
                if (createdAttributes.isSymbolicLink || !createdAttributes.isDirectory) {
                    throw java.io.IOException("native library extraction directory is not a directory")
                }
                if (supportsPosix) {
                    val posixAttributes = java.nio.file.Files.readAttributes(
                        created,
                        java.nio.file.attribute.PosixFileAttributes::class.java,
                        java.nio.file.LinkOption.NOFOLLOW_LINKS,
                    )
                    if (posixAttributes.permissions() != ownerPermissions) {
                        throw java.io.IOException("native library extraction directory is not owner-only")
                    }
                }
                val directory = created.toFile()
                directory.deleteOnExit()
                bundledLibraryDirectory = directory
                return directory
            } catch (failure: Throwable) {
                createdPath?.let { path ->
                    try {
                        java.nio.file.Files.deleteIfExists(path)
                    } catch (cleanupFailure: Throwable) {
                        if (cleanupFailure !== failure) {
                            failure.addSuppressed(cleanupFailure)
                        }
                    }
                }
                throw failure
            }
        }
    }

    private fun bundledLibraryResourceCandidates(mappedName: String): List<String> {
        val candidates = mutableListOf<String>()
        for (directory in desktopNativeDirectories()) {
            candidates += "/$directory/$mappedName"
            candidates += "/native/$directory/$mappedName"
        }
        candidates += "/$mappedName"
        return candidates
    }

    private fun desktopNativeDirectories(): List<String> {
        val osName = System.getProperty("os.name").orEmpty().lowercase()
        val osArch = System.getProperty("os.arch").orEmpty().lowercase()
        return when {
{% for platform in resource_platforms %}            ({% for operating_system in platform.operating_systems() %}osName.contains("{{ operating_system }}"){% if !loop.last %} || {% endif %}{% endfor %}) &&
                ({% for architecture in platform.architectures() %}osArch == "{{ architecture }}"{% if !loop.last %} || {% endif %}{% endfor %}) ->
                listOf({% for directory in platform.directories() %}"{{ directory }}"{% if !loop.last %}, {% endif %}{% endfor %})
{% endfor %}            else -> emptyList()
        }
    }
{%- endif %}
